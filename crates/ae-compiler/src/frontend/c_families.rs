//! Legacy C family names still used by frontend type display and unit tests.
//! The pure C backend owns the real layout; these helpers only keep the
//! historical `ae_gvec` / `ae_strvec` / `ae_map*` spellings available.

use super::{CompileContext, FloatTy, Type, TypeDisplay};

/// ADR-0235: a generic vector's element maps onto the C family that carries it.
pub(in crate::frontend) fn vector_family(ctx: &CompileContext, elem: usize) -> &'static str {
    match ctx.vector_elem(elem) {
        Type::String => "ae_strvec",
        _ => "ae_gvec",
    }
}

/// ADR-0235: a generic map's key/value pair maps onto the C family that carries it.
pub(in crate::frontend) fn map_family(ctx: &CompileContext, id: usize) -> &'static str {
    let (key, value) = ctx.map_types(id);
    match (key, value) {
        (Type::Int(_), Type::Float(FloatTy::F64)) => "ae_imapf",
        (_, Type::Float(FloatTy::F64)) => "ae_mapf",
        (Type::String, Type::String) => "ae_maps",
        (Type::Int(_), Type::String) => "ae_imaps",
        (Type::Int(_), _) => "ae_imap",
        _ => "ae_map",
    }
}

pub(in crate::frontend) fn c_type_field(ty: Type, ctx: &CompileContext) -> String {
    match ty {
        Type::Vector(id) => vector_family(ctx, id).to_owned(),
        Type::VectorRef(id) => format!("const {} *", vector_family(ctx, id)),
        Type::MapOf(id) => map_family(ctx, id).to_owned(),
        Type::MapRef(id) => format!("const {} *", map_family(ctx, id)),
        other => other.c_temp(ctx).trim_end().to_owned(),
    }
}
