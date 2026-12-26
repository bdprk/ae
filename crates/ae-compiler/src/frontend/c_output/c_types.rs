//! C type mapping for AE types, fields, parameters, returns, and gvec drop thunks.

use super::*;

/// ADR-0235 migration: a generic vector's element maps onto the C family that
/// currently carries it. Later slices extend this to arbitrary element kinds.
pub(in crate::frontend) fn vector_family(ctx: &CompileContext, elem: usize) -> &'static str {
    match ctx.vector_elem(elem) {
        // The string family keeps its arena (zero-copy split/lines) until the
        // stdlib takeover; every other element rides the generic header.
        Type::String => "ae_strvec",
        _ => "ae_gvec",
    }
}

/// The drop routine an `ae_gvec` of this element needs, or `NULL` for a Copy
/// element (nothing to release). The thunk wraps the element's own release so
/// the vector header can call it through `void *` (ADR-0235 slice 4).
pub(in crate::frontend) fn gvec_drop_expr(ctx: &CompileContext, elem: usize, structs: &[StructDef], enums: &[EnumDef]) -> String {
    if vector_family(ctx, elem) != "ae_gvec" { return "NULL".to_owned(); }
    if !is_owned_type(ctx.vector_elem(elem), structs, enums) { return "NULL".to_owned(); }
    format!("ae_gdrop{elem}")
}

/// One thunk definition per owned element type, emitted only when generated
/// code names it (the pruner's reachability already saw the release symbol).
pub(in crate::frontend) fn gvec_drop_thunk(ctx: &CompileContext, elem: usize, structs: &[StructDef], enums: &[EnumDef]) -> Option<String> {
    if vector_family(ctx, elem) != "ae_gvec" { return None; }
    let element = ctx.vector_elem(elem);
    if !is_owned_type(element, structs, enums) { return None; }
    let release = match element {
        Type::Vector(inner) => format!("{}_release", vector_family(ctx, inner)),
        Type::MapOf(id) => format!("{}_release", map_family(ctx, id)),
        Type::Struct(k) => format!("ae_t{k}_release"),
        Type::Enum(_, k) => format!("ae_e{k}_release"),
        Type::DynTrait(_) => return Some(format!("static void ae_gdrop{elem}(void *p) {{ ae_dyn_release((AeDynObj **)p); }}\n")),
        // A string element rides its own family, so a gvec never stores one.
        _ => return None,
    };
    let c_ty = c_type_field(element, ctx);
    Some(format!("static void ae_gdrop{elem}(void *p) {{ {release}(({c_ty} *)p); }}\n"))
}

/// Drop thunk for a generic map value. Vector values release through the
/// vector family; a non-Copy struct releases through its own helper.
pub(in crate::frontend) fn gmap_drop_expr(ctx: &CompileContext, structs: &[StructDef], enums: &[EnumDef], map_id: usize) -> String {
    match ctx.map_types(map_id).1 {
        Type::Vector(_) | Type::MapOf(_) => format!("ae_gmdrop{map_id}"),
        Type::Struct(sid) if structs.get(sid).is_some_and(|def| !def.is_copy) => format!("ae_gmdrop{map_id}"),
        Type::Enum(_, eid) if enums.get(eid).is_some_and(|def| !def.is_copy) => format!("ae_gmdrop{map_id}"),
        _ => "NULL".to_owned(),
    }
}

/// Copy thunk for a generic map read. `Vec[string]` clones through
/// `ae_strvec_copy_copy`; `Vec[T]` of Copy elements clones through
/// `ae_gvec_copy_copy`; a struct with owned fields clones through
/// `ae_gmcopy`.
pub(in crate::frontend) fn gmap_copy_expr(ctx: &CompileContext, structs: &[StructDef], enums: &[EnumDef], map_id: usize) -> String {
    match ctx.map_types(map_id).1 {
        Type::Vector(elem) if matches!(ctx.vector_elem(elem), Type::String) => {
            "ae_strvec_copy_copy".to_owned()
        }
        Type::Vector(elem)
            if matches!(ctx.vector_elem(elem), Type::Vector(inner) if matches!(ctx.vector_elem(inner), Type::String)) =>
        {
            "ae_gvec_copy_strvecs".to_owned()
        }
        Type::Vector(elem) if matches!(ctx.vector_elem(elem), Type::Vector(_)) => {
            "ae_gvec_copy_vecs".to_owned()
        }
        Type::Vector(elem)
            if matches!(ctx.vector_elem(elem), Type::Struct(sid) if !struct_memcpy_ok(sid, structs, enums)) =>
        {
            format!("ae_gmcopy{map_id}")
        }
        Type::Vector(elem) if matches!(ctx.vector_elem(elem), Type::MapOf(_)) => {
            format!("ae_gmcopy{map_id}")
        }
        Type::Vector(elem)
            if matches!(ctx.vector_elem(elem), Type::Enum(_, eid) if enums.get(eid).is_some_and(|def| !def.is_copy)) =>
        {
            format!("ae_gmcopy{map_id}")
        }
        Type::Vector(_) => "ae_gvec_copy_copy".to_owned(),
        Type::Struct(sid) if !struct_memcpy_ok(sid, structs, enums) => format!("ae_gmcopy{map_id}"),
        Type::Enum(_, eid) if enums.get(eid).is_some_and(|def| !def.is_copy) => format!("ae_gmcopy{map_id}"),
        Type::MapOf(id) => format!("{}_copy_copy", map_family(ctx, id)),
        _ => "NULL".to_owned(),
    }
}

pub(in crate::frontend) fn gmap_drop_thunk(ctx: &CompileContext, structs: &[StructDef], enums: &[EnumDef], map_id: usize) -> Option<String> {
    let value = ctx.map_types(map_id).1;
    let c_ty = c_type_field(value, ctx);
    match value {
        Type::Vector(elem) => {
            let release = format!("{}_release", vector_family(ctx, elem));
            Some(format!("static void ae_gmdrop{map_id}(void *p) {{ {release}(({c_ty} *)p); }}\n"))
        }
        Type::Struct(sid) if structs.get(sid).is_some_and(|def| !def.is_copy) => {
            Some(format!("static void ae_gmdrop{map_id}(void *p) {{ ae_t{sid}_release(({c_ty} *)p); }}\n"))
        }
        Type::Enum(_, eid) if enums.get(eid).is_some_and(|def| !def.is_copy) => {
            Some(format!("static void ae_gmdrop{map_id}(void *p) {{ ae_e{eid}_release(({c_ty} *)p); }}\n"))
        }
        Type::MapOf(id) => {
            let release = format!("{}_release", map_family(ctx, id));
            Some(format!("static void ae_gmdrop{map_id}(void *p) {{ {release}(({c_ty} *)p); }}\n"))
        }
        _ => None,
    }
}

pub(in crate::frontend) fn gmap_copy_thunk(ctx: &CompileContext, structs: &[StructDef], enums: &[EnumDef], map_id: usize) -> Option<String> {
    match ctx.map_types(map_id).1 {
        Type::Struct(sid) if !struct_memcpy_ok(sid, structs, enums) => {
            let c_ty = c_type_field(Type::Struct(sid), ctx);
            let mut body = format!("    {c_ty} *d = dst;\n    const {c_ty} *s = src;\n    *d = *s;\n");
            emit_struct_clone_fields(&mut body, "d", "s", sid, ctx, structs, enums);
            Some(format!(
                "static void ae_gmcopy{map_id}(void *dst, const void *src, size_t line, size_t column) {{\n{body}}}\n"
            ))
        }
        Type::Enum(_, eid) if enums.get(eid).is_some_and(|def| !def.is_copy) => {
            let c_ty = c_type_field(Type::Enum("", eid), ctx);
            let mut body = format!("    {c_ty} *d = dst;\n    const {c_ty} *s = src;\n    *d = *s;\n");
            emit_enum_clone_fields(&mut body, "d", "s", eid, ctx, structs, enums);
            Some(format!(
                "static void ae_gmcopy{map_id}(void *dst, const void *src, size_t line, size_t column) {{\n{body}}}\n"
            ))
        }
        Type::Vector(elem) => {
            match ctx.vector_elem(elem) {
                Type::MapOf(inner) => {
                    let c_ty = c_type_field(Type::MapOf(inner), ctx);
                    let copy = format!("{}_copy_copy", map_family(ctx, inner));
                    Some(format!(
                        "static void ae_gmcopy{map_id}(void *dst, const void *src, size_t line, size_t column) {{\n    const ae_gvec *from = src;\n    ae_gvec *to = dst;\n    *to = ae_gvec_new(from->elem_size, from->drop, line, column);\n    for (int64_t i = 0; i < from->len; i++) {{\n        const {c_ty} *src_elem = ae_gvec_at(from, i, line, column);\n        {c_ty} cloned = {{0}};\n        {copy}(&cloned, src_elem, line, column);\n        ae_gvec_push(to, &cloned, line, column);\n    }}\n}}\n"
                    ))
                }
                Type::Struct(sid) if !struct_memcpy_ok(sid, structs, enums) => {
                    let c_ty = c_type_field(Type::Struct(sid), ctx);
                    let mut clone = String::new();
                    emit_struct_clone_fields(&mut clone, "(&cloned)", "src_elem", sid, ctx, structs, enums);
                    Some(format!(
                        "static void ae_gmcopy{map_id}(void *dst, const void *src, size_t line, size_t column) {{\n    const ae_gvec *from = src;\n    ae_gvec *to = dst;\n    *to = ae_gvec_new(from->elem_size, from->drop, line, column);\n    for (int64_t i = 0; i < from->len; i++) {{\n        const {c_ty} *src_elem = ae_gvec_at(from, i, line, column);\n        {c_ty} cloned = *src_elem;\n{clone}        ae_gvec_push(to, &cloned, line, column);\n    }}\n}}\n"
                    ))
                }
                Type::Enum(_, eid) if enums.get(eid).is_some_and(|def| !def.is_copy) => {
                    let c_ty = c_type_field(Type::Enum("", eid), ctx);
                    let mut clone = String::new();
                    emit_enum_clone_fields(&mut clone, "(&cloned)", "src_elem", eid, ctx, structs, enums);
                    Some(format!(
                        "static void ae_gmcopy{map_id}(void *dst, const void *src, size_t line, size_t column) {{\n    const ae_gvec *from = src;\n    ae_gvec *to = dst;\n    *to = ae_gvec_new(from->elem_size, from->drop, line, column);\n    for (int64_t i = 0; i < from->len; i++) {{\n        const {c_ty} *src_elem = ae_gvec_at(from, i, line, column);\n        {c_ty} cloned = *src_elem;\n{clone}        ae_gvec_push(to, &cloned, line, column);\n    }}\n}}\n"
                    ))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn struct_memcpy_ok(sid: usize, structs: &[StructDef], enums: &[EnumDef]) -> bool {
    let Some(def) = structs.get(sid) else { return false; };
    def.fields.iter().all(|(_, ty)| match ty {
        Type::String | Type::Vector(_) | Type::MapOf(_) => false,
        Type::Struct(inner) => structs.get(*inner).is_some_and(|inner_def| inner_def.is_copy) || struct_memcpy_ok(*inner, structs, enums),
        Type::Enum(_, eid) => enums.get(*eid).is_some_and(|def| def.is_copy),
        other => is_copy_type(*other, structs, enums),
    })
}

fn emit_struct_clone_fields(body: &mut String, dst: &str, src: &str, sid: usize, ctx: &CompileContext, structs: &[StructDef], enums: &[EnumDef]) {
    let Some(def) = structs.get(sid) else { return; };
    for (name, ty) in &def.fields {
        match ty {
            Type::String => {
                body.push_str(&format!(
                    "    {dst}->{name} = ae_str_copy_view(AE_VIEW({src}->{name}), line, column);\n"
                ));
            }
            Type::Vector(elem) => {
                emit_vector_field_clone(body, &format!("{dst}->{name}"), &format!("{src}->{name}"), *elem, ctx, structs, enums);
            }
            Type::MapOf(id) => {
                let copy = format!("{}_copy_copy", map_family(ctx, *id));
                body.push_str(&format!("    {copy}(&{dst}->{name}, &{src}->{name}, line, column);\n"));
            }
            Type::Struct(inner) if !struct_memcpy_ok(*inner, structs, enums) => {
                let nested_dst = format!("(&{dst}->{name})");
                let nested_src = format!("(&{src}->{name})");
                emit_struct_clone_fields(body, &nested_dst, &nested_src, *inner, ctx, structs, enums);
            }
            Type::Enum(_, eid) if enums.get(*eid).is_some_and(|def| !def.is_copy) => {
                let nested_dst = format!("(&{dst}->{name})");
                let nested_src = format!("(&{src}->{name})");
                emit_enum_clone_fields(body, &nested_dst, &nested_src, *eid, ctx, structs, enums);
            }
            _ => {}
        }
    }
}

fn emit_vector_field_clone(body: &mut String, dst: &str, src: &str, elem: usize, ctx: &CompileContext, structs: &[StructDef], enums: &[EnumDef]) {
    match ctx.vector_elem(elem) {
        Type::String => {
            body.push_str(&format!("    ae_strvec_copy_copy(&{dst}, &{src}, line, column);\n"));
        }
        Type::Vector(inner) if matches!(ctx.vector_elem(inner), Type::String) => {
            body.push_str(&format!("    ae_gvec_copy_strvecs(&{dst}, &{src}, line, column);\n"));
        }
        Type::Vector(_) => {
            body.push_str(&format!("    ae_gvec_copy_vecs(&{dst}, &{src}, line, column);\n"));
        }
        Type::Struct(sid) if !struct_memcpy_ok(sid, structs, enums) => {
            let c_ty = c_type_field(Type::Struct(sid), ctx);
            let mut clone = String::new();
            emit_struct_clone_fields(&mut clone, "(&cloned)", "src_elem", sid, ctx, structs, enums);
            body.push_str(&format!(
                "    {{\n        const ae_gvec *from = &{src};\n        ae_gvec *to = &{dst};\n        *to = ae_gvec_new(from->elem_size, from->drop, line, column);\n        for (int64_t i = 0; i < from->len; i++) {{\n            const {c_ty} *src_elem = ae_gvec_at(from, i, line, column);\n            {c_ty} cloned = *src_elem;\n{clone}            ae_gvec_push(to, &cloned, line, column);\n        }}\n    }}\n"
            ));
        }
        Type::MapOf(id) => {
            let c_ty = c_type_field(Type::MapOf(id), ctx);
            let copy = format!("{}_copy_copy", map_family(ctx, id));
            body.push_str(&format!(
                "    {{\n        const ae_gvec *from = &{src};\n        ae_gvec *to = &{dst};\n        *to = ae_gvec_new(from->elem_size, from->drop, line, column);\n        for (int64_t i = 0; i < from->len; i++) {{\n            const {c_ty} *src_elem = ae_gvec_at(from, i, line, column);\n            {c_ty} cloned = {{0}};\n            {copy}(&cloned, src_elem, line, column);\n            ae_gvec_push(to, &cloned, line, column);\n        }}\n    }}\n"
            ));
        }
        Type::Enum(_, eid) if enums.get(eid).is_some_and(|def| !def.is_copy) => {
            let c_ty = c_type_field(Type::Enum("", eid), ctx);
            let mut clone = String::new();
            emit_enum_clone_fields(&mut clone, "(&cloned)", "src_elem", eid, ctx, structs, enums);
            body.push_str(&format!(
                "    {{\n        const ae_gvec *from = &{src};\n        ae_gvec *to = &{dst};\n        *to = ae_gvec_new(from->elem_size, from->drop, line, column);\n        for (int64_t i = 0; i < from->len; i++) {{\n            const {c_ty} *src_elem = ae_gvec_at(from, i, line, column);\n            {c_ty} cloned = *src_elem;\n{clone}            ae_gvec_push(to, &cloned, line, column);\n        }}\n    }}\n"
            ));
        }
        _ => {
            body.push_str(&format!("    ae_gvec_copy_copy(&{dst}, &{src}, line, column);\n"));
        }
    }
}

fn emit_enum_clone_fields(body: &mut String, dst: &str, src: &str, eid: usize, ctx: &CompileContext, structs: &[StructDef], enums: &[EnumDef]) {
    let Some(def) = enums.get(eid) else { return; };
    body.push_str(&format!("    switch ({src}->tag) {{\n"));
    for (vidx, (_, fields)) in def.variants.iter().enumerate() {
        if fields.is_empty() {
            continue;
        }
        body.push_str(&format!("    case AE_E{eid}_{vidx}:\n"));
        for (index, ty) in fields.iter().enumerate() {
            let dst_f = format!("{dst}->u.v{vidx}.p{index}");
            let src_f = format!("{src}->u.v{vidx}.p{index}");
            match ty {
                Type::String => {
                    body.push_str(&format!(
                        "        {dst_f} = ae_str_copy_view(AE_VIEW({src_f}), line, column);\n"
                    ));
                }
                Type::Vector(elem) => {
                    emit_vector_field_clone(body, &dst_f, &src_f, *elem, ctx, structs, enums);
                }
                Type::MapOf(id) => {
                    let copy = format!("{}_copy_copy", map_family(ctx, *id));
                    body.push_str(&format!("        {copy}(&{dst_f}, &{src_f}, line, column);\n"));
                }
                Type::Struct(sid) if !struct_memcpy_ok(*sid, structs, enums) => {
                    emit_struct_clone_fields(body, &format!("(&{dst_f})"), &format!("(&{src_f})"), *sid, ctx, structs, enums);
                }
                Type::Enum(_, inner) if enums.get(*inner).is_some_and(|inner_def| !inner_def.is_copy) => {
                    emit_enum_clone_fields(body, &format!("(&{dst_f})"), &format!("(&{src_f})"), *inner, ctx, structs, enums);
                }
                _ => {}
            }
        }
        body.push_str("        break;\n");
    }
    body.push_str("    }\n");
}

/// Moved-map sentinel: the six scalar families keep `slots`, `ae_gmap` keeps
/// `keys`.
pub(in crate::frontend) fn map_moved_probe(ctx: &CompileContext, map_id: usize, slot: usize) -> String {
    if map_family(ctx, map_id) == "ae_gmap" {
        format!("v{slot}.cap < 0")
    } else {
        format!("!v{slot}.slots")
    }
}

/// ADR-0235 migration: a generic map's key/value pair maps onto the C family
/// that currently carries it. An i64 key selects the `ae_imap`/`ae_imaps`
/// family; a string key keeps `ae_map`/`ae_mapf`/`ae_maps`.
pub(in crate::frontend) fn map_family(ctx: &CompileContext, id: usize) -> &'static str {
    let (key, value) = ctx.map_types(id);
    match (key, value) {
        (Type::Int(_), Type::Float(FloatTy::F64)) => "ae_imapf",
        (_, Type::Float(FloatTy::F64)) => "ae_mapf",
        (Type::String, Type::String) => "ae_maps",
        (Type::Int(_), Type::String) => "ae_imaps",
        (Type::Int(_), Type::Int(IntTy::I64)) => "ae_imap",
        (Type::String, Type::Int(IntTy::I64)) => "ae_map",
        _ => "ae_gmap",
    }
}

pub(in crate::frontend) fn c_type_field(ty: Type, ctx: &CompileContext) -> String {
    match ty {
        Type::Int(width) => width.c_name().to_owned(),
        Type::Bool => "bool".to_owned(),
        Type::Float(width) => width.c_name().to_owned(),
        Type::Char => "uint32_t".to_owned(),
        Type::Unit => "uint8_t".to_owned(),
        Type::String => "ae_string".to_owned(),
        Type::StrView => "ae_strview".to_owned(),
        Type::Vector(id) => vector_family(ctx, id).to_owned(),
        // A slice is a borrowed fat pointer; the same struct serves every
        // element kind (ADR-0236). A mutable slice carries the same value.
        Type::Slice(_) | Type::SliceMut(_) => "ae_slice".to_owned(),
        Type::MapOf(id) => map_family(ctx, id).to_owned(),
        // A borrowed map is a pointer to the owner's header (ADR-0245); the
        // map calls consume it without the `&` a value place takes.
        Type::MapRef(id) => format!("const {} *", map_family(ctx, id)),
        Type::Struct(k) => format!("ae_t{k}"),
        // Unreachable: there is no syntax for a borrow-typed field; the value
        // keeps the pointer shape so a future slip prints valid C.
        Type::StructRef(k) => format!("const ae_t{k} *"),
        Type::StructMut(k) => format!("ae_t{k} *"),
        Type::Enum(_, k) => format!("ae_e{k}"),
        Type::VectorRef(id) => format!("const {} *", vector_family(ctx, id)),
        Type::ArrayOf(elem, n) => format!("{} [{n}]", c_type_field(ctx.array_elem(elem), ctx)),
        // Unreachable: there is no syntax for a cursor-typed field.
        Type::Tokens => "ae_tokens".to_owned(),
        // Unreachable: no syntax for a closure-typed field.
        Type::Closure(_) => "void".to_owned(),
        Type::Fn(sig) => format!("ae_fn_t{sig}"),
        // Unreachable: thread handles bind as locals only (spec/concurrency.md
        // §2, like pointers); the pointer shape keeps a future slip valid C.
        Type::Thread(_) => "void *".to_owned(),
        // Unreachable: an atomic-typed field has no syntax yet; the struct
        // shape keeps a future slip valid C.
        Type::Atomic => "ae_atomic".to_owned(),
        // Unreachable: a shared-typed field has no syntax yet; the struct
        // shape keeps a future slip valid C.
        Type::Shared(_) => "ae_shared".to_owned(),
        Type::Mutex => "ae_mutex".to_owned(),
        Type::Guard => "ae_guard".to_owned(),
        Type::Chan => "ae_chan".to_owned(),
        Type::Exec => "ae_exec".to_owned(),
        Type::TaskScope => "ae_task_scope".to_owned(),
        Type::Pool => "ae_pool".to_owned(),
        // A pointer to a named type spells the C tag form (`struct ae_t2 *`),
        // so a struct may reference itself through a pointer field: inside
        // the tagged typedef the tag is already declared, while the typedef
        // name is not complete until the closing brace.
        Type::Ptr(id) => match ctx.ptr_pointee(id) {
            Type::Struct(k) => format!("const struct ae_t{k} *"),
            // The enum layout is a tagged `typedef struct ae_e{k}` (layouts),
            // so the tag form is forward-declarable inside another type.
            Type::Enum(_, k) => format!("const struct ae_e{k} *"),
            other => format!("const {} *", c_type_field(other, ctx)),
        },
        Type::PtrMut(id) => match ctx.ptr_pointee(id) {
            Type::Struct(k) => format!("struct ae_t{k} *"),
            Type::Enum(_, k) => format!("struct ae_e{k} *"),
            other => format!("{} *", c_type_field(other, ctx)),
        },
        Type::DynTrait(_) => "AeDynObj *".to_owned(),
    }
}

pub(in crate::frontend) fn c_type(ty: Type, id: usize, declaration: bool, ctx: &CompileContext) -> String {
    match ty {
        Type::Int(width) => format!("{} v{id}", width.c_name()),
        Type::Bool => format!("bool v{id}"),
        Type::Float(width) => format!("{} v{id}", width.c_name()),
        Type::Char => format!("uint32_t v{id}"),
        Type::Unit => "void".to_owned(),
        Type::String => format!("ae_string v{id}"),
        Type::StrView => format!("ae_strview v{id}"),
        Type::Vector(elem) => format!("{} v{id}", vector_family(ctx, elem)),
        Type::Slice(_) | Type::SliceMut(_) => format!("ae_slice v{id}"),
        Type::MapOf(map_id) => format!("{} v{id}", map_family(ctx, map_id)),
        Type::MapRef(map_id) => format!("const {} *v{id}", map_family(ctx, map_id)),
        Type::Struct(k) => format!("ae_t{k} v{id}"),
        Type::StructRef(k) if declaration => format!("const ae_t{k} *v{id}"),
        Type::StructRef(k) => format!("const ae_t{k} *"),
        Type::StructMut(k) if declaration => format!("ae_t{k} *v{id}"),
        Type::StructMut(k) => format!("ae_t{k} *"),
        Type::Enum(_, k) => format!("ae_e{k} v{id}"),
        Type::VectorRef(elem) if declaration => format!("const {} *v{id}", vector_family(ctx, elem)),
        Type::VectorRef(elem) => format!("const {} *", vector_family(ctx, elem)),
        Type::Tokens if declaration => format!("ae_tokens v{id}"),
        Type::Tokens => "ae_tokens".to_owned(),
        // Never declared: a closure has no storage.
        Type::Closure(_) => "void".to_owned(),
        // The handle is one heap slot: spawn allocates it, join consumes it.
        Type::Thread(_) if declaration => format!("void *v{id}"),
        Type::Thread(_) => "void *".to_owned(),
        Type::Atomic if declaration => format!("ae_atomic v{id}"),
        Type::Atomic => "ae_atomic".to_owned(),
        Type::Shared(_) if declaration => format!("ae_shared v{id}"),
        Type::Shared(_) => "ae_shared".to_owned(),
        Type::Mutex if declaration => format!("ae_mutex v{id}"),
        Type::Mutex => "ae_mutex".to_owned(),
        Type::Guard if declaration => format!("ae_guard v{id}"),
        Type::Guard => "ae_guard".to_owned(),
        Type::Chan if declaration => format!("ae_chan v{id}"),
        Type::Chan => "ae_chan".to_owned(),
        Type::Exec if declaration => format!("ae_exec v{id}"),
        Type::Exec => "ae_exec".to_owned(),
        Type::TaskScope if declaration => format!("ae_task_scope v{id}"),
        Type::TaskScope => "ae_task_scope".to_owned(),
        Type::Pool if declaration => format!("ae_pool v{id}"),
        Type::Pool => "ae_pool".to_owned(),
        // A function pointer parameter declares its name inside the pointer
        // parens, the way C requires.
        Type::Fn(sig) => {
            let (params, ret) = ctx.fn_sig(sig);
            let c_params = if params.is_empty() { "void".to_owned() } else { params.iter().map(|t| match t {
                Type::VectorRef(_) | Type::StructRef(_) | Type::StructMut(_) | Type::ArrayOf(..) => c_type(*t, 0, false, ctx),
                _ => t.c_temp(ctx).trim_end().to_owned(),
            }).collect::<Vec<_>>().join(", ") };
            let c_ret = c_return(ret, ctx);
            if declaration {
                format!("{c_ret} (*v{id})({c_params})")
            } else {
                format!("{c_ret} (*)({c_params})")
            }
        }
        Type::ArrayOf(elem, _) if declaration => format!("const {} *v{id}", c_type_field(ctx.array_elem(elem), ctx)),
        Type::ArrayOf(elem, _) => format!("const {} *", c_type_field(ctx.array_elem(elem), ctx)),
        // M2.12 slice 2: a pointer binds as a plain local (no release, no
        // move tracking), so the declaration is the plain C pointer form.
        Type::Ptr(pid) if declaration => format!("const {} *v{id}", c_type_field(ctx.ptr_pointee(pid), ctx)),
        Type::Ptr(pid) => format!("const {} *", c_type_field(ctx.ptr_pointee(pid), ctx)),
        Type::PtrMut(pid) if declaration => format!("{} *v{id}", c_type_field(ctx.ptr_pointee(pid), ctx)),
        Type::PtrMut(pid) => format!("{} *", c_type_field(ctx.ptr_pointee(pid), ctx)),
        Type::DynTrait(_) if declaration => format!("AeDynObj *v{id}"),
        Type::DynTrait(_) => "AeDynObj *".to_owned(),
    }
}

// Return type of a generated C function: the same spelling the expression
// temporaries use, without the variable name.
pub(in crate::frontend) fn c_return(ty: Type, ctx: &CompileContext) -> String {
    match ty {
        Type::Fn(sig) => format!("ae_fn_t{sig}"),
        Type::Bool => "bool".to_owned(),
        Type::Int(width) => width.c_name().to_owned(),
        Type::Float(width) => width.c_name().to_owned(),
        Type::Char => "uint32_t".to_owned(),
        Type::Unit => "void".to_owned(),
        Type::String => "ae_string".to_owned(),
        Type::StrView => "ae_strview".to_owned(),
        Type::Vector(_) => c_type_field(ty, ctx),
        Type::MapOf(_) => c_type_field(ty, ctx),
        Type::Struct(k) => format!("ae_t{k}"),
        Type::Enum(_, k) => format!("ae_e{k}"),
        // Copy-semantics runtime handles keep their runtime type when
        // returned from a generated function; the scalar-default fallback
        // would lose the handle representation.
        Type::Atomic => "ae_atomic".to_owned(),
        Type::Shared(_) => "ae_shared".to_owned(),
        Type::Mutex => "ae_mutex".to_owned(),
        Type::Guard => "ae_guard".to_owned(),
        Type::Chan => "ae_chan".to_owned(),
        Type::Exec => "ae_exec".to_owned(),
        Type::TaskScope => "ae_task_scope".to_owned(),
        Type::Pool => "ae_pool".to_owned(),
        // A raw pointer return keeps its star: the extern-prototype contract
        // must match the runtime definition exactly (ADR-0208's allocator
        // bridge returns int64_t* from a void* wrapper).
        Type::Ptr(id) => format!("const {} *", c_type_field(ctx.ptr_pointee(id), ctx)),
        Type::PtrMut(id) => format!("{} *", c_type_field(ctx.ptr_pointee(id), ctx)),
        Type::DynTrait(_) => "AeDynObj *".to_owned(),
        _ => "int64_t".to_owned(),
    }
}
