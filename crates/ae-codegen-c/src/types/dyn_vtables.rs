//! Trait-object layout, vtable adapters and constructors for the pure backend.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use ae_mir::DynReceiver;
use ae_ty::{DefId, TyKind};

use super::ModuleTypes;
use crate::CodegenError;

impl ModuleTypes {
    /// Defines the owned trait-object header and its release helpers. A
    /// struct field of type `dyn Trait` names `AeDynObj *`, so the definition
    /// must precede the module's struct typedefs.
    pub fn emit_dyn_prelude(&self, out: &mut String) {
        out.push_str(
            "\ntypedef struct AeDynObj {\n\
             \x20   const void *vt;\n\
             \x20   void *data;\n\
             \x20   void (*drop)(void *);\n\
             } AeDynObj;\n\
             static inline void ae_dyn_release(AeDynObj **obj) {\n\
             \x20   if (!obj || !*obj) return;\n\
             \x20   if ((*obj)->drop) (*obj)->drop((*obj)->data);\n\
             \x20   free(*obj);\n\
             \x20   *obj = NULL;\n\
             }\n\
             static inline AeDynObj *ae_dyn_take(AeDynObj **slot) {\n\
             \x20   AeDynObj *value = *slot;\n\
             \x20   *slot = NULL;\n\
             \x20   return value;\n\
             }\n\
             static inline void ae_dyn_release_elem(void *p) {\n\
             \x20   ae_dyn_release((AeDynObj **)p);\n\
             }\n",
        );
    }

    /// Emits one vtable type per trait, then every concrete vtable's drop
    /// function, adapters, table and constructor.
    pub fn emit_dyn_support(
        &self,
        out: &mut String,
        def_map: &BTreeMap<DefId, String>,
    ) -> Result<(), CodegenError> {
        let mut traits = BTreeSet::new();
        for vtable in self.dyn_vtables.values() {
            if !traits.insert(vtable.trait_id) {
                continue;
            }
            let _ = writeln!(out, "typedef struct ae_vt_{} {{", vtable.trait_id);
            if vtable.methods.is_empty() {
                out.push_str("    int empty;\n");
            } else {
                for (mid, method) in vtable.methods.iter().enumerate() {
                    let ret = self.c_type(method.ret);
                    let mut params = vec!["void *self".to_owned()];
                    params.extend(method.params.iter().map(|ty| self.c_type(*ty)));
                    let _ = writeln!(
                        out,
                        "    {ret} (*m{mid})({});",
                        params.join(", ")
                    );
                }
            }
            let _ = writeln!(out, "}} ae_vt_{};", vtable.trait_id);
        }
        if !traits.is_empty() {
            out.push('\n');
        }

        for (vtid, vtable) in &self.dyn_vtables {
            let TyKind::Struct(sid) = vtable.concrete else {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: "<dyn vtable>".to_owned(),
                    detail: format!(
                        "trait object for trait #{} is backed by {:?}, not a struct",
                        vtable.trait_id, vtable.concrete
                    ),
                });
            };
            let c_ty = self.c_type(vtable.concrete);
            let _ = writeln!(out, "static void ae_dyn_drop_{vtid}(void *raw) {{");
            let _ = writeln!(out, "    {c_ty} *value = ({c_ty} *)raw;");
            let _ = writeln!(out, "    ae_rel_struct_{sid}(value);");
            out.push_str("    free(raw);\n}\n");

            for (mid, method) in vtable.methods.iter().enumerate() {
                let ret = self.c_type(method.ret);
                let mut params = vec!["void *self".to_owned()];
                params.extend(
                    method
                        .params
                        .iter()
                        .enumerate()
                        .map(|(index, ty)| format!("{} v{index}", self.c_type(*ty))),
                );
                let _ = writeln!(
                    out,
                    "static {ret} ae_vt_{}_{}_m{mid}({}) {{",
                    vtable.trait_id,
                    vtid,
                    params.join(", ")
                );
                let constness = if method.receiver == DynReceiver::Shared {
                    "const "
                } else {
                    ""
                };
                let _ = writeln!(
                    out,
                    "    {constness}{c_ty} *receiver = ({constness}{c_ty} *)self;"
                );
                let name = def_map.get(&method.function).ok_or_else(|| {
                    CodegenError::UnresolvedCall {
                        body_name: "<dyn vtable>".to_owned(),
                        def_id: method.function,
                    }
                })?;
                let mut call_args = vec!["(void *)receiver".to_owned()];
                call_args.extend((0..method.params.len()).map(|index| format!("v{index}")));
                let _ = writeln!(out, "    return {name}({});", call_args.join(", "));
                out.push_str("}\n");
            }

            let fields = if vtable.methods.is_empty() {
                "0".to_owned()
            } else {
                (0..vtable.methods.len())
                    .map(|mid| format!("ae_vt_{}_{}_m{mid}", vtable.trait_id, vtid))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let _ = writeln!(
                out,
                "static const ae_vt_{} ae_vt_{}_{} = {{ {fields} }};",
                vtable.trait_id, vtable.trait_id, vtid
            );
            let _ = writeln!(out, "static AeDynObj *ae_dyn_new_{vtid}({c_ty} value) {{");
            let _ = writeln!(
                out,
                "    {c_ty} *data = ({c_ty} *)ae_alloc_try(sizeof({c_ty}));"
            );
            out.push_str("    if (!data) ae_trap(\"out of memory\");\n");
            out.push_str("    *data = value;\n");
            out.push_str(
                "    AeDynObj *obj = (AeDynObj *)ae_alloc_try(sizeof(AeDynObj));\n",
            );
            out.push_str("    if (!obj) ae_trap(\"out of memory\");\n");
            let _ = writeln!(out, "    obj->vt = &ae_vt_{}_{};", vtable.trait_id, vtid);
            out.push_str("    obj->data = data;\n");
            let _ = writeln!(out, "    obj->drop = ae_dyn_drop_{vtid};");
            out.push_str("    return obj;\n}\n");
        }
        if !self.dyn_vtables.is_empty() {
            out.push('\n');
        }
        Ok(())
    }
}
