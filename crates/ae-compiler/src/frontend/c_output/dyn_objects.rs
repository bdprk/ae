use std::fmt::Write as _;

use super::*;
use super::c_types::{c_return, c_type, c_type_field, map_family, vector_family};

fn param_decl(ty: Type, id: usize, ctx: &CompileContext) -> String {
    if ty == Type::Unit {
        format!("uint8_t v{id}")
    } else {
        c_type(ty, id, true, ctx)
    }
}

fn param_value(ty: Type, id: usize) -> String {
    if ty == Type::Unit {
        "0".to_owned()
    } else {
        format!("v{id}")
    }
}

fn concrete_release(ty: Type, value: &str, ctx: &CompileContext, structs: &[StructDef], enums: &[EnumDef]) -> Option<String> {
    match ty {
        Type::String => Some(format!("    ae_str_release({value});")),
        Type::Vector(id) => Some(format!("    {}_release({value});", vector_family(ctx, id))),
        Type::MapOf(id) => Some(format!("    {}_release({value});", map_family(ctx, id))),
        Type::Struct(id) if !structs[id].is_copy => Some(format!("    ae_t{id}_release({value});")),
        Type::Enum(_, id) if !enums[id].is_copy => Some(format!("    ae_e{id}_release({value});")),
        Type::Thread(_) => Some(format!("    ae_free(*{value});")),
        Type::Guard => Some(format!("    ae_mutex_unlock({value});")),
        Type::TaskScope => Some(format!("    ae_scope_release({value});")),
        _ => None,
    }
}

pub(in crate::frontend) fn emit_dyn_support(ctx: &CompileContext, structs: &[StructDef], enums: &[EnumDef]) -> String {
    let vtables = ctx.dyn_vtables();
    if vtables.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "\nstruct AeDynObj {\n    const void *vt;\n    void *data;\n    void (*drop)(void *);\n};\n\
static void ae_dyn_release(AeDynObj **obj) {\n    if (!obj || !*obj) return;\n    if ((*obj)->drop) (*obj)->drop((*obj)->data);\n    ae_free(*obj);\n    *obj = NULL;\n}\n",
    );
    let mut emitted_traits = HashSet::new();
    for vtable in vtables {
        if emitted_traits.insert(vtable.trait_id) {
            let methods = &vtable.methods;
            let _ = writeln!(out, "typedef struct ae_vt_{} {{", vtable.trait_id);
            if methods.is_empty() {
                out.push_str("    int empty;\n");
            } else {
                for (mid, method) in methods.iter().enumerate() {
                    let ret = c_return(method.ret, ctx);
                    let mut params = vec!["void *self".to_owned()];
                    params.extend(method.params.iter().enumerate().map(|(index, ty)| param_decl(*ty, index + 1, ctx)));
                    let _ = writeln!(out, "    {ret} (*m{mid})({});", params.join(", "));
                }
            }
            out.push_str("} ae_vt_");
            let _ = write!(out, "{};\n", vtable.trait_id);
        }
    }
    for (vtid, vtable) in vtables.iter().enumerate() {
        let c_ty = c_type_field(vtable.concrete, ctx);
        let release = concrete_release(vtable.concrete, "value", ctx, structs, enums);
        let _ = writeln!(out, "\nstatic void ae_dyn_drop_{vtid}(void *raw) {{");
        let _ = writeln!(out, "    {c_ty} *value = ({c_ty} *)raw;");
        if let Some(release) = release {
            let _ = writeln!(out, "{release}");
        }
        out.push_str("    ae_free(raw);\n}\n");
        for (mid, method) in vtable.methods.iter().enumerate() {
            let ret = c_return(method.ret, ctx);
            let mut params = vec!["void *self".to_owned()];
            params.extend(method.params.iter().enumerate().map(|(index, ty)| param_decl(*ty, index + 1, ctx)));
            let _ = writeln!(out, "static {ret} ae_vt_{}_{}_m{mid}({}) {{", vtable.trait_id, vtid, params.join(", "));
            let Type::Struct(sid) = vtable.concrete else { unreachable!("trait objects are backed by structs") };
            let constness = if method.receiver == ReceiverKind::Shared { "const " } else { "" };
            let _ = writeln!(out, "    {constness}ae_t{sid} *receiver = ({constness}ae_t{sid} *)self;");
            let mut call_args = vec!["receiver".to_owned()];
            call_args.extend(method.params.iter().enumerate().map(|(index, ty)| param_value(*ty, index + 1)));
            let call = format!("ae_fn_{}({})", method.function_id, call_args.join(", "));
            if method.ret == Type::Unit {
                let _ = writeln!(out, "    {call};\n}}");
            } else {
                let _ = writeln!(out, "    return {call};\n}}");
            }
        }
        let fields = if vtable.methods.is_empty() {
            "0".to_owned()
        } else {
            (0..vtable.methods.len()).map(|mid| format!("ae_vt_{}_{}_m{mid}", vtable.trait_id, vtid)).collect::<Vec<_>>().join(", ")
        };
        let _ = writeln!(out, "static const ae_vt_{} ae_vt_{}_{} = {{ {fields} }};", vtable.trait_id, vtable.trait_id, vtid);
        let _ = writeln!(out, "static AeDynObj *ae_dyn_new_{vtid}({c_ty} value) {{");
        let _ = writeln!(out, "    {c_ty} *data = ({c_ty} *)ae_alloc(sizeof({c_ty}), 0, 0);");
        out.push_str("    *data = value;\n");
        out.push_str("    AeDynObj *obj = (AeDynObj *)ae_alloc(sizeof(AeDynObj), 0, 0);\n");
        let _ = writeln!(out, "    obj->vt = &ae_vt_{}_{};", vtable.trait_id, vtid);
        out.push_str("    obj->data = data;\n");
        let _ = writeln!(out, "    obj->drop = ae_dyn_drop_{vtid};");
        out.push_str("    return obj;\n}\n");
    }
    out
}
