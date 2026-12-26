//! Topological C11 `typedef`, ownership helper, and spawn trampoline emission.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use ae_ty::{DefId, IntTy, TyKind};

use crate::CodegenError;

use super::{c_type_name_in, ModuleTypes, TypeDefKey};

impl ModuleTypes {
    pub fn emit_typedefs(
        &self,
        out: &mut String,
        def_map: &BTreeMap<DefId, String>,
    ) -> Result<(), CodegenError> {
        let mut all_keys = BTreeSet::new();
        for &id in self.structs.keys() {
            all_keys.insert(TypeDefKey::Struct(id));
        }
        for &id in self.closures.keys() {
            all_keys.insert(TypeDefKey::Closure(id));
        }
        for &id in self.enums.keys() {
            all_keys.insert(TypeDefKey::Enum(id));
        }
        for &(elem_id, len) in self.arrays.keys() {
            all_keys.insert(TypeDefKey::Array(elem_id, len));
        }
        for &sig in self.fn_sigs.keys() {
            all_keys.insert(TypeDefKey::FnSig(sig));
        }

        let mut visited = BTreeSet::new();
        let mut visiting = BTreeSet::new();

        for key in all_keys {
            self.emit_typedef_topo(key, out, &mut visited, &mut visiting, def_map)?;
        }
        if !visited.is_empty() {
            out.push('\n');
        }
        Ok(())
    }

    /// Emits one context struct and entry trampoline per lifted function a
    /// spawn site names. The trampoline calls the lifted function (its
    /// parameters are the captured slots), so this runs after the function
    /// forward declarations.
    pub fn emit_task_entries(
        &self,
        out: &mut String,
        def_map: &BTreeMap<DefId, String>,
    ) -> Result<(), CodegenError> {
        for (closure_id, slots) in &self.task_spawns {
            let id = closure_id.0;
            let name = def_map.get(closure_id).ok_or_else(|| CodegenError::UnresolvedCall {
                body_name: "<spawn>".to_owned(),
                def_id: *closure_id,
            })?;
            let ctx = format!("ae_task_ctx_{id}");
            if slots.is_empty() {
                let _ = writeln!(out, "typedef struct {{ uint8_t _empty; }} {ctx};");
            } else {
                let _ = writeln!(out, "typedef struct {{");
                for (i, ty) in slots.iter().enumerate() {
                    let _ = writeln!(out, "    {} f{i};", self.c_type(*ty));
                }
                let _ = writeln!(out, "}} {ctx};");
            }
            let args = (0..slots.len())
                .map(|i| format!("c->f{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(out, "static void ae_task_entry_{id}(void *raw) {{");
            let _ = writeln!(out, "    {ctx} *c = ({ctx} *)raw;");
            let _ = writeln!(out, "    (void)c;");
            let _ = writeln!(out, "    {name}({args});");
            let _ = writeln!(out, "}}");
        }
        if !self.task_spawns.is_empty() {
            out.push('\n');
        }
        for (closure_id, (slots, ret)) in &self.thread_spawns {
            let id = closure_id.0;
            let name = def_map.get(closure_id).ok_or_else(|| CodegenError::UnresolvedCall {
                body_name: "<spawn>".to_owned(),
                def_id: *closure_id,
            })?;
            let ctx = format!("ae_thread_ctx_{id}");
            let ret_c = self.c_type(*ret);
            let _ = writeln!(out, "typedef struct {{");
            let _ = writeln!(out, "    {ret_c} ret;");
            for (i, ty) in slots.iter().enumerate() {
                let _ = writeln!(out, "    {} f{i};", self.c_type(*ty));
            }
            let _ = writeln!(out, "}} {ctx};");
            let args = (0..slots.len())
                .map(|i| format!("c->f{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(out, "static void ae_thread_entry_{id}(void *raw) {{");
            let _ = writeln!(out, "    {ctx} *c = ({ctx} *)raw;");
            let _ = writeln!(out, "    c->ret = {name}({args});");
            let _ = writeln!(out, "}}");
        }
        if !self.thread_spawns.is_empty() {
            out.push('\n');
        }
        // A spawned `fn() -> T` value rides the context next to the return
        // slot; the trampoline calls through the packaged pointer. A spawn
        // callable takes no parameters, so the call passes none.
        for &sig in &self.thread_fn_spawns {
            let Some((_, ret)) = self.fn_sigs.get(&sig) else {
                continue;
            };
            let ret_c = self.c_type(*ret);
            let _ = writeln!(out, "typedef struct {{");
            let _ = writeln!(out, "    {ret_c} ret;");
            let _ = writeln!(out, "    ae_fn_t{sig} fn;");
            let _ = writeln!(out, "}} ae_thread_fncall_{sig};");
            let _ = writeln!(out, "static void ae_thread_entry_f{sig}(void *raw) {{");
            let _ = writeln!(
                out,
                "    ae_thread_fncall_{sig} *c = (ae_thread_fncall_{sig} *)raw;"
            );
            let _ = writeln!(out, "    c->ret = c->fn();");
            let _ = writeln!(out, "}}");
        }
        if !self.thread_fn_spawns.is_empty() {
            out.push('\n');
        }
        Ok(())
    }

    fn emit_typedef_topo(
        &self,
        key: TypeDefKey,
        out: &mut String,
        visited: &mut BTreeSet<TypeDefKey>,
        visiting: &mut BTreeSet<TypeDefKey>,
        def_map: &BTreeMap<DefId, String>,
    ) -> Result<(), CodegenError> {
        if visited.contains(&key) {
            return Ok(());
        }
        if !visiting.insert(key) {
            return Err(CodegenError::TypeCycle {
                detail: format!("cyclic value type dependency involving {key:?}"),
            });
        }

        for dep in self.direct_deps(key) {
            self.emit_typedef_topo(dep, out, visited, visiting, def_map)?;
        }

        visiting.remove(&key);
        visited.insert(key);
        self.emit_single_typedef(key, out);
        // Ownership helpers follow each definition in the same topological
        // order: a helper may call only helpers of types it depends on, and
        // those were emitted before this type was complete.
        self.emit_ownership_helpers(key, out, def_map);
        Ok(())
    }

    /// Emits `ae_rel_*` (release the owned value in this slot) and
    /// `ae_take_*` (copy the value out and leave the slot empty) for one
    /// nominal type. A move takes the value; a drop releases it. Both are
    /// idempotent on an empty slot, which is what lets conservative release
    /// lists coexist with moves.
    fn emit_ownership_helpers(
        &self,
        key: TypeDefKey,
        out: &mut String,
        def_map: &BTreeMap<DefId, String>,
    ) {
        match key {
            TypeDefKey::Struct(id) => {
                let fields = self.structs.get(&id).map(Vec::as_slice).unwrap_or(&[]);
                self.emit_record_helpers(out, "struct", id, fields, def_map);
                // Element thunk: lets a vector of this struct release one
                // element in place through the same helper.
                let _ = writeln!(
                    out,
                    "static inline void ae_rel_struct_elem_{id}(void *p) {{ ae_rel_struct_{id}((ae_struct_{id} *)p); }}"
                );
            }
            TypeDefKey::Closure(id) => {
                let fields = self.closures.get(&id).map(Vec::as_slice).unwrap_or(&[]);
                self.emit_record_helpers(out, "closure", id, fields, def_map);
            }
            TypeDefKey::Enum(id) => {
                self.emit_enum_helpers(out, id);
                let _ = writeln!(
                    out,
                    "static inline void ae_rel_enum_elem_{id}(void *p) {{ ae_rel_enum_{id}((ae_enum_{id} *)p); }}"
                );
            }
            // Arrays are Copy-shaped in the pure backend for now; owned
            // element arrays arrive with the container stage.
            TypeDefKey::Array(_, _) | TypeDefKey::FnSig(_) => {}
        }
    }

    fn emit_record_helpers(
        &self,
        out: &mut String,
        kind: &str,
        id: usize,
        fields: &[Option<TyKind>],
        def_map: &BTreeMap<DefId, String>,
    ) {
        let ty = format!("ae_{kind}_{id}");
        let _ = writeln!(out, "static inline void ae_rel_{kind}_{id}({ty} *v) {{");
        // A Copy-only record has no release statements; keep the parameter
        // named for the signature but silent for -Wunused-parameter.
        let _ = writeln!(out, "    (void)v;");
        if kind == "struct"
            && let Some((drop_id, drop_ret, live)) = self.drop_fns.get(&id)
        {
            // One user drop call per value: a moved-from slot is zeroed (the
            // flag is false) and a second release returns immediately. A
            // `#[repr(C)]` struct carries no flag (its layout is a C-ABI
            // promise), so its drop runs directly — the legacy backend emits
            // the same call.
            if !live.is_empty() {
                let _ = writeln!(out, "    if (!v->{live}) return;");
                let _ = writeln!(out, "    v->{live} = false;");
            }
            let drop_name = def_map.get(drop_id).map(String::as_str).unwrap_or("");
            if !drop_name.is_empty() {
                let _ = writeln!(
                    out,
                    "    extern {} {drop_name}(void *);",
                    self.c_type(*drop_ret)
                );
                let _ = writeln!(out, "    {drop_name}((void *)v);");
            }
        }
        for (idx, field) in fields.iter().enumerate() {
            if let Some(field_ty) = field {
                self.emit_release_field(out, &format!("v->f{idx}"), *field_ty);
            }
        }
        let _ = writeln!(out, "}}");
        let _ = writeln!(out, "static inline {ty} ae_take_{kind}_{id}({ty} *v) {{");
        let _ = writeln!(out, "    {ty} out = *v;");
        let _ = writeln!(out, "    *v = ({ty}){{0}};");
        let _ = writeln!(out, "    return out;");
        let _ = writeln!(out, "}}");
    }

    fn emit_enum_helpers(&self, out: &mut String, id: usize) {
        let _ = writeln!(out, "static inline void ae_rel_enum_{id}(ae_enum_{id} *v) {{");
        let _ = writeln!(out, "    switch (v->tag) {{");
        if let Some(variants) = self.enums.get(&id) {
            for (variant, fields) in variants {
                if !fields.iter().any(|f| f.is_some()) {
                    continue;
                }
                let _ = writeln!(out, "        case {variant}:");
                for (idx, field) in fields.iter().enumerate() {
                    if let Some(field_ty) = field {
                        self.emit_release_field(
                            out,
                            &format!("v->u.v{variant}.f{idx}"),
                            *field_ty,
                        );
                    }
                }
                let _ = writeln!(out, "            break;");
            }
        }
        let _ = writeln!(out, "    }}");
        let _ = writeln!(out, "}}");
        let _ = writeln!(
            out,
            "static inline ae_enum_{id} ae_take_enum_{id}(ae_enum_{id} *v) {{"
        );
        let _ = writeln!(out, "    ae_enum_{id} out = *v;");
        let _ = writeln!(out, "    *v = (ae_enum_{id}){{0}};");
        let _ = writeln!(out, "    return out;");
        let _ = writeln!(out, "}}");
    }

    fn emit_release_field(&self, out: &mut String, accessor: &str, field_ty: TyKind) {
        match field_ty {
            TyKind::String => {
                let _ = writeln!(out, "    ae_str_release(&{accessor});");
            }
            TyKind::Struct(id) if self.structs.contains_key(&id) => {
                let _ = writeln!(out, "    ae_rel_struct_{id}(&{accessor});");
            }
            TyKind::Enum(_, id) if self.enums.contains_key(&id) => {
                let _ = writeln!(out, "    ae_rel_enum_{id}(&{accessor});");
            }
            TyKind::Vector(_) => {
                let _ = writeln!(out, "    ae_vec_release(&{accessor});");
            }
            TyKind::MapOf(id) => {
                let family = match self.map_types.get(&id) {
                    Some((TyKind::String, TyKind::String)) => "ae_maps",
                    Some((TyKind::String, TyKind::Int(ae_ty::IntTy::I64) | TyKind::Float(_))) => "ae_map",
                    Some((TyKind::Int(_), TyKind::Float(_))) => "ae_imapf",
                    Some((TyKind::Int(_), TyKind::String)) => "ae_imaps",
                    Some((TyKind::Int(_), TyKind::Int(ae_ty::IntTy::I64))) => "ae_imap",
                    Some(_) => "ae_gmap",
                    _ => "ae_map",
                };
                let _ = writeln!(out, "    {family}_release(&{accessor});");
            }
            TyKind::DynTrait(_) => {
                let _ = writeln!(out, "    ae_dyn_release(&{accessor});");
            }
            _ => {}
        }
    }

    fn direct_deps(&self, key: TypeDefKey) -> Vec<TypeDefKey> {
        let mut deps = Vec::new();
        let mut push_ty = |ty: TyKind| match ty {
            TyKind::Struct(id) => deps.push(TypeDefKey::Struct(id)),
            TyKind::Closure(id) => deps.push(TypeDefKey::Closure(id)),
            TyKind::Enum(_, id) => deps.push(TypeDefKey::Enum(id)),
            TyKind::ArrayOf(elem_id, len) => deps.push(TypeDefKey::Array(elem_id, len)),
            // A struct field may hold a function pointer; its typedef must
            // exist before the struct that names it.
            TyKind::Fn(sig) => deps.push(TypeDefKey::FnSig(sig)),
            _ => {}
        };

        match key {
            TypeDefKey::Struct(id) => {
                if let Some(fields) = self.structs.get(&id) {
                    for f in fields.iter().flatten() {
                        push_ty(*f);
                    }
                }
            }
            TypeDefKey::Closure(id) => {
                if let Some(fields) = self.closures.get(&id) {
                    for f in fields.iter().flatten() {
                        push_ty(*f);
                    }
                }
            }
            TypeDefKey::Enum(id) => {
                if let Some(variants) = self.enums.get(&id) {
                    for fields in variants.values() {
                        for f in fields.iter().flatten() {
                            push_ty(*f);
                        }
                    }
                }
            }
            TypeDefKey::Array(elem_id, len) => {
                if let Some(Some(elem_ty)) = self.arrays.get(&(elem_id, len)) {
                    push_ty(*elem_ty);
                }
            }
            TypeDefKey::FnSig(sig) => {
                if let Some((params, ret)) = self.fn_sigs.get(&sig) {
                    for ty in params {
                        push_ty(*ty);
                    }
                    push_ty(*ret);
                }
            }
        }
        deps
    }

    fn emit_single_typedef(&self, key: TypeDefKey, out: &mut String) {
        match key {
            TypeDefKey::Struct(id) => {
                let fields = self.structs.get(&id).map(Vec::as_slice).unwrap_or(&[]);
                // An empty live name means a repr(C) struct: its layout
                // carries no hidden flag.
                let live = self
                    .drop_fns
                    .get(&id)
                    .map(|(_, _, live)| live.as_str())
                    .filter(|live| !live.is_empty());
                emit_struct_typedef(out, &format!("ae_struct_{id}"), fields, live, &self.map_types);
            }
            TypeDefKey::Closure(id) => {
                let fields = self.closures.get(&id).map(Vec::as_slice).unwrap_or(&[]);
                emit_struct_typedef(out, &format!("ae_closure_{id}"), fields, None, &self.map_types);
            }
            TypeDefKey::Enum(id) => {
                let variants = self.enums.get(&id);
                let _ = writeln!(out, "typedef struct {{");
                let _ = writeln!(out, "    int32_t tag;");
                let _ = writeln!(out, "    union {{");
                let mut has_fields = false;
                if let Some(variants) = variants {
                    for (v_idx, fields) in variants {
                        if !fields.is_empty() {
                            has_fields = true;
                            let _ = writeln!(out, "        struct {{");
                            for (f_idx, f_ty) in fields.iter().enumerate() {
                                let c_ty = c_type_name_in(
                                    &self.map_types,
                                    f_ty.unwrap_or(TyKind::Int(IntTy::I64)),
                                );
                                let _ = writeln!(out, "            {c_ty} f{f_idx};");
                            }
                            let _ = writeln!(out, "        }} v{v_idx};");
                        }
                    }
                }
                if !has_fields {
                    let _ = writeln!(out, "        uint8_t _empty;");
                }
                let _ = writeln!(out, "    }} u;");
                let _ = writeln!(out, "}} ae_enum_{id};");
            }
            TypeDefKey::Array(elem_id, len) => {
                let elem_ty = self
                    .arrays
                    .get(&(elem_id, len))
                    .and_then(|t| *t)
                    .unwrap_or(TyKind::Int(IntTy::I64));
                let c_ty = self.c_type(elem_ty);
                if len == 0 {
                    let _ = writeln!(
                        out,
                        "typedef struct {{ uint8_t _empty; }} ae_array_{elem_id}_{len};"
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "typedef struct {{ {c_ty} data[{len}]; }} ae_array_{elem_id}_{len};"
                    );
                }
            }
            TypeDefKey::FnSig(sig) => {
                let (params, ret) = self
                    .fn_sigs
                    .get(&sig)
                    .cloned()
                    .unwrap_or_else(|| (Vec::new(), TyKind::Unit));
                let params = if params.is_empty() {
                    "void".to_owned()
                } else {
                    params
                        .iter()
                        .map(|ty| self.c_type(*ty))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let _ = writeln!(
                    out,
                    "typedef {} (*ae_fn_t{sig})({params});",
                    self.c_type(ret)
                );
            }
        }
    }
}

impl ModuleTypes {
    /// Clone thunks for generic maps whose struct values own heap fields.
    pub fn emit_gmap_copy_thunks(&self, out: &mut String) {
        for (&map_id, &(_, value)) in &self.map_types {
            match value {
                TyKind::Struct(sid) if !self.struct_memcpy_ok(sid) => {
                    let c_ty = self.c_type(value);
                    let mut body = format!("    {c_ty} *d = dst;\n    const {c_ty} *s = src;\n    *d = *s;\n");
                    self.emit_struct_clone_fields(&mut body, "d", "s", sid);
                    let _ = writeln!(
                        out,
                        "static void ae_gmcopy{map_id}(void *dst, const void *src) {{\n{body}}}"
                    );
                }
                TyKind::Enum(_, eid) if !self.enum_memcpy_ok(eid) => {
                    let c_ty = self.c_type(value);
                    let mut body = format!("    {c_ty} *d = dst;\n    const {c_ty} *s = src;\n    *d = *s;\n");
                    self.emit_enum_clone_fields(&mut body, "d", "s", eid);
                    let _ = writeln!(
                        out,
                        "static void ae_gmcopy{map_id}(void *dst, const void *src) {{\n{body}}}"
                    );
                }
                TyKind::Vector(elem) => {
                    match self.vector_elem(elem) {
                        Some(TyKind::MapOf(inner)) => {
                            let c_ty = self.c_type(TyKind::MapOf(inner));
                            let family = match self.map_types.get(&inner) {
                                Some((TyKind::String, TyKind::String)) => "ae_maps",
                                Some((TyKind::String, TyKind::Int(ae_ty::IntTy::I64) | TyKind::Float(_))) => "ae_map",
                                Some((TyKind::Int(_), TyKind::Float(_))) => "ae_imapf",
                                Some((TyKind::Int(_), TyKind::String)) => "ae_imaps",
                                Some((TyKind::Int(_), TyKind::Int(ae_ty::IntTy::I64))) => "ae_imap",
                                Some(_) => "ae_gmap",
                                None => "ae_map",
                            };
                            let _ = write!(
                                out,
                                "static void ae_gmcopy{map_id}(void *dst, const void *src) {{\n    const ae_vec *from = src;\n    ae_vec *to = dst;\n    *to = ae_vec_new(from->elem_size, from->drop);\n    for (int64_t i = 0; i < from->len; i++) {{\n        const {c_ty} *src_elem = (const {c_ty} *)((const char *)from->data + (size_t)i * (size_t)from->elem_size);\n        {c_ty} cloned = {{0}};\n        {family}_copy_copy(&cloned, src_elem);\n        ae_vec_push(to, &cloned);\n    }}\n}}\n"
                            );
                        }
                        Some(TyKind::Struct(sid)) if !self.struct_memcpy_ok(sid) => {
                            let c_ty = self.c_type(TyKind::Struct(sid));
                            let mut clone = String::new();
                            self.emit_struct_clone_fields(&mut clone, "(&cloned)", "src_elem", sid);
                            let _ = write!(
                                out,
                                "static void ae_gmcopy{map_id}(void *dst, const void *src) {{\n    const ae_vec *from = src;\n    ae_vec *to = dst;\n    *to = ae_vec_new(from->elem_size, from->drop);\n    for (int64_t i = 0; i < from->len; i++) {{\n        const {c_ty} *src_elem = (const {c_ty} *)((const char *)from->data + (size_t)i * (size_t)from->elem_size);\n        {c_ty} cloned = *src_elem;\n{clone}        ae_vec_push(to, &cloned);\n    }}\n}}\n"
                            );
                        }
                        Some(TyKind::Enum(_, eid)) if !self.enum_memcpy_ok(eid) => {
                            let c_ty = self.c_type(TyKind::Enum("", eid));
                            let mut clone = String::new();
                            self.emit_enum_clone_fields(&mut clone, "(&cloned)", "src_elem", eid);
                            let _ = write!(
                                out,
                                "static void ae_gmcopy{map_id}(void *dst, const void *src) {{\n    const ae_vec *from = src;\n    ae_vec *to = dst;\n    *to = ae_vec_new(from->elem_size, from->drop);\n    for (int64_t i = 0; i < from->len; i++) {{\n        const {c_ty} *src_elem = (const {c_ty} *)((const char *)from->data + (size_t)i * (size_t)from->elem_size);\n        {c_ty} cloned = *src_elem;\n{clone}        ae_vec_push(to, &cloned);\n    }}\n}}\n"
                            );
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    fn emit_struct_clone_fields(&self, body: &mut String, dst: &str, src: &str, sid: usize) {
        let Some(fields) = self.structs.get(&sid) else { return; };
        for (idx, field) in fields.iter().enumerate() {
            match field {
                Some(TyKind::String) => {
                    let _ = writeln!(body, "    {dst}->f{idx} = ae_str_clone({src}->f{idx});");
                }
                Some(TyKind::Vector(elem)) => {
                    self.emit_vector_field_clone(body, &format!("{dst}->f{idx}"), &format!("{src}->f{idx}"), *elem);
                }
                Some(TyKind::MapOf(id)) => {
                    let family = match self.map_types.get(id) {
                        Some((TyKind::String, TyKind::String)) => "ae_maps",
                        Some((TyKind::String, TyKind::Int(ae_ty::IntTy::I64) | TyKind::Float(_))) => "ae_map",
                        Some((TyKind::Int(_), TyKind::Float(_))) => "ae_imapf",
                        Some((TyKind::Int(_), TyKind::String)) => "ae_imaps",
                        Some((TyKind::Int(_), TyKind::Int(ae_ty::IntTy::I64))) => "ae_imap",
                        Some(_) => "ae_gmap",
                        None => "ae_map",
                    };
                    let _ = writeln!(body, "    {family}_copy_copy(&{dst}->f{idx}, &{src}->f{idx});");
                }
                Some(TyKind::Struct(inner)) if !self.struct_memcpy_ok(*inner) => {
                    let nested_dst = format!("(&{dst}->f{idx})");
                    let nested_src = format!("(&{src}->f{idx})");
                    self.emit_struct_clone_fields(body, &nested_dst, &nested_src, *inner);
                }
                Some(TyKind::Enum(_, eid)) if !self.enum_memcpy_ok(*eid) => {
                    let nested_dst = format!("(&{dst}->f{idx})");
                    let nested_src = format!("(&{src}->f{idx})");
                    self.emit_enum_clone_fields(body, &nested_dst, &nested_src, *eid);
                }
                _ => {}
            }
        }
    }

    fn emit_vector_field_clone(&self, body: &mut String, dst: &str, src: &str, elem: usize) {
        match self.vector_elem(elem) {
            Some(TyKind::String) => {
                let _ = writeln!(body, "    ae_vec_copy_str(&{dst}, &{src});");
            }
            Some(TyKind::Vector(inner)) if self.vector_elem(inner) == Some(TyKind::String) => {
                let _ = writeln!(body, "    ae_vec_copy_strvecs(&{dst}, &{src});");
            }
            Some(TyKind::Vector(_)) => {
                let _ = writeln!(body, "    ae_vec_copy_vecs(&{dst}, &{src});");
            }
            Some(TyKind::Struct(sid)) if !self.struct_memcpy_ok(sid) => {
                let c_ty = self.c_type(TyKind::Struct(sid));
                let mut clone = String::new();
                self.emit_struct_clone_fields(&mut clone, "(&cloned)", "src_elem", sid);
                let _ = write!(
                    body,
                    "    {{\n        const ae_vec *from = &{src};\n        ae_vec *to = &{dst};\n        *to = ae_vec_new(from->elem_size, from->drop);\n        for (int64_t i = 0; i < from->len; i++) {{\n            const {c_ty} *src_elem = (const {c_ty} *)((const char *)from->data + (size_t)i * (size_t)from->elem_size);\n            {c_ty} cloned = *src_elem;\n{clone}            ae_vec_push(to, &cloned);\n        }}\n    }}\n"
                );
            }
            Some(TyKind::MapOf(id)) => {
                let c_ty = self.c_type(TyKind::MapOf(id));
                let family = match self.map_types.get(&id) {
                    Some((TyKind::String, TyKind::String)) => "ae_maps",
                    Some((TyKind::String, TyKind::Int(ae_ty::IntTy::I64) | TyKind::Float(_))) => "ae_map",
                    Some((TyKind::Int(_), TyKind::Float(_))) => "ae_imapf",
                    Some((TyKind::Int(_), TyKind::String)) => "ae_imaps",
                    Some((TyKind::Int(_), TyKind::Int(ae_ty::IntTy::I64))) => "ae_imap",
                    Some(_) => "ae_gmap",
                    None => "ae_map",
                };
                let _ = write!(
                    body,
                    "    {{\n        const ae_vec *from = &{src};\n        ae_vec *to = &{dst};\n        *to = ae_vec_new(from->elem_size, from->drop);\n        for (int64_t i = 0; i < from->len; i++) {{\n            const {c_ty} *src_elem = (const {c_ty} *)((const char *)from->data + (size_t)i * (size_t)from->elem_size);\n            {c_ty} cloned = {{0}};\n            {family}_copy_copy(&cloned, src_elem);\n            ae_vec_push(to, &cloned);\n        }}\n    }}\n"
                );
            }
            Some(TyKind::Enum(_, eid)) if !self.enum_memcpy_ok(eid) => {
                let c_ty = self.c_type(TyKind::Enum("", eid));
                let mut clone = String::new();
                self.emit_enum_clone_fields(&mut clone, "(&cloned)", "src_elem", eid);
                let _ = write!(
                    body,
                    "    {{\n        const ae_vec *from = &{src};\n        ae_vec *to = &{dst};\n        *to = ae_vec_new(from->elem_size, from->drop);\n        for (int64_t i = 0; i < from->len; i++) {{\n            const {c_ty} *src_elem = (const {c_ty} *)((const char *)from->data + (size_t)i * (size_t)from->elem_size);\n            {c_ty} cloned = *src_elem;\n{clone}            ae_vec_push(to, &cloned);\n        }}\n    }}\n"
                );
            }
            _ => {
                let _ = writeln!(body, "    ae_vec_copy_copy(&{dst}, &{src});");
            }
        }
    }

    fn emit_enum_clone_fields(&self, body: &mut String, dst: &str, src: &str, eid: usize) {
        let Some(variants) = self.enums.get(&eid) else { return; };
        let _ = writeln!(body, "    switch ({src}->tag) {{");
        for (vidx, fields) in variants {
            if fields.iter().all(|field| field.is_none()) {
                continue;
            }
            let _ = writeln!(body, "    case {vidx}:");
            for (index, field) in fields.iter().enumerate() {
                let Some(field_ty) = field else { continue; };
                let dst_f = format!("{dst}->u.v{vidx}.f{index}");
                let src_f = format!("{src}->u.v{vidx}.f{index}");
                match field_ty {
                    TyKind::String => {
                        let _ = writeln!(body, "        {dst_f} = ae_str_clone({src_f});");
                    }
                    TyKind::Vector(elem) => {
                        self.emit_vector_field_clone(body, &dst_f, &src_f, *elem);
                    }
                    TyKind::MapOf(id) => {
                        let family = match self.map_types.get(id) {
                            Some((TyKind::String, TyKind::String)) => "ae_maps",
                            Some((TyKind::String, TyKind::Int(ae_ty::IntTy::I64) | TyKind::Float(_))) => "ae_map",
                            Some((TyKind::Int(_), TyKind::Float(_))) => "ae_imapf",
                            Some((TyKind::Int(_), TyKind::String)) => "ae_imaps",
                            Some((TyKind::Int(_), TyKind::Int(ae_ty::IntTy::I64))) => "ae_imap",
                            Some(_) => "ae_gmap",
                            None => "ae_map",
                        };
                        let _ = writeln!(body, "        {family}_copy_copy(&{dst_f}, &{src_f});");
                    }
                    TyKind::Struct(sid) if !self.struct_memcpy_ok(*sid) => {
                        self.emit_struct_clone_fields(body, &format!("(&{dst_f})"), &format!("(&{src_f})"), *sid);
                    }
                    TyKind::Enum(_, inner) if !self.enum_memcpy_ok(*inner) => {
                        self.emit_enum_clone_fields(body, &format!("(&{dst_f})"), &format!("(&{src_f})"), *inner);
                    }
                    _ => {}
                }
            }
            let _ = writeln!(body, "        break;");
        }
        let _ = writeln!(body, "    }}");
    }
}

fn emit_struct_typedef(
    out: &mut String,
    name: &str,
    fields: &[Option<TyKind>],
    live: Option<&str>,
    map_types: &BTreeMap<usize, (TyKind, TyKind)>,
) {
    if fields.is_empty() && live.is_none() {
        let _ = writeln!(out, "typedef struct {{ uint8_t _empty; }} {name};");
        return;
    }
    let _ = writeln!(out, "typedef struct {{");
    for (idx, f_ty) in fields.iter().enumerate() {
        let c_ty = c_type_name_in(map_types, f_ty.unwrap_or(TyKind::Int(IntTy::I64)));
        let _ = writeln!(out, "    {c_ty} f{idx};");
    }
    if let Some(live) = live {
        let _ = writeln!(out, "    bool {live};");
    }
    let _ = writeln!(out, "}} {name};");
}
