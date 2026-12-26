//! C11 type name mapping and integer bound constants.

use std::collections::BTreeMap;

use ae_ty::{FloatTy, IntTy, TyKind};

/// Returns `(min_expr, max_expr)` C11 constant expressions for `ity`.
pub(crate) fn int_c_bounds(ity: IntTy) -> (&'static str, &'static str) {
    match ity {
        IntTy::I8 => ("INT8_MIN", "INT8_MAX"),
        IntTy::I16 => ("INT16_MIN", "INT16_MAX"),
        IntTy::I32 => ("INT32_MIN", "INT32_MAX"),
        IntTy::I64 => ("INT64_MIN", "INT64_MAX"),
        IntTy::Isize => ("INTPTR_MIN", "INTPTR_MAX"),
        IntTy::U8 => ("0", "UINT8_MAX"),
        IntTy::U16 => ("0", "UINT16_MAX"),
        IntTy::U32 => ("0", "UINT32_MAX"),
        IntTy::U64 => ("0", "UINT64_MAX"),
        IntTy::Usize => ("0", "UINTPTR_MAX"),
    }
}

/// Maps a [`TyKind`] to its C11 type name. Scalar and container shapes whose
/// C name is fixed; the map families depend on the interned value type and go
/// through [`c_type_name_in`].
pub(crate) fn c_type_name(ty: TyKind) -> String {
    match ty {
        TyKind::Int(w) => w.c_name().to_owned(),
        TyKind::Float(FloatTy::F32) => "float".to_owned(),
        TyKind::Float(FloatTy::F64) => "double".to_owned(),
        TyKind::Bool => "bool".to_owned(),
        TyKind::Char => "uint32_t".to_owned(),
        TyKind::Unit => "ae_unit_t".to_owned(),
        // Owned and borrowed strings share one C representation (ADR-0238):
        // the `owned` flag says whether this value must free the bytes.
        TyKind::String | TyKind::StrView => "ae_str".to_owned(),
        TyKind::Struct(id) => format!("ae_struct_{id}"),
        // A closure value is the lifted function's address: the legacy
        // backend spells it `void` and calls it through a resolved function
        // name, and the pure pipeline carries the same address constant.
        TyKind::Closure(_) => "void *".to_owned(),
        TyKind::Enum(_, id) => format!("ae_enum_{id}"),
        TyKind::ArrayOf(elem_id, len) => format!("ae_array_{elem_id}_{len}"),
        // A function value is a typed function pointer (typedef emitted per
        // signature), never an opaque `void *`.
        TyKind::Fn(sig) => format!("ae_fn_t{sig}"),
        TyKind::Vector(_) => "ae_vec".to_owned(),
        // A borrowed vector is a pointer to the owner's header; indexing and
        // length reads go through the pointer.
        TyKind::VectorRef(_) => "ae_vec *".to_owned(),
        // A slice is a fat pointer value; mutable windows share the header
        // and differ only in what the source allows.
        TyKind::Slice(_) | TyKind::SliceMut(_) => "ae_slice".to_owned(),
        TyKind::Tokens => "ae_tokens".to_owned(),
        TyKind::Atomic => "ae_atomic".to_owned(),
        TyKind::MapOf(_) | TyKind::MapRef(_) => "ae_map".to_owned(),
        TyKind::Exec => "ae_exec".to_owned(),
        TyKind::Thread(_) => "ae_thread_slot *".to_owned(),
        TyKind::DynTrait(_) => "AeDynObj *".to_owned(),
        TyKind::Shared(_) => "ae_shared".to_owned(),
        TyKind::Mutex => "ae_mutex".to_owned(),
        TyKind::Guard => "ae_guard".to_owned(),
        TyKind::Chan => "ae_chan".to_owned(),
        TyKind::TaskScope => "ae_task_scope".to_owned(),
        TyKind::Pool => "ae_pool".to_owned(),
        TyKind::StructRef(_)
        | TyKind::StructMut(_)
        | TyKind::Ptr(_)
        | TyKind::PtrMut(_) => "void *".to_owned(),
    }
}

/// The C name of a type whose map families depend on the interned key/value
/// pair: a string key with a string value is the `ae_maps` family, a string
/// key with a scalar value is `ae_map` (the pure runtime serves both scalar
/// widths from one header), and an i64 key selects the `ae_imap`/`ae_imaps`
/// family. `map_types` is the body's (or module's) map interner table.
pub(crate) fn c_type_name_in(
    map_types: &BTreeMap<usize, (TyKind, TyKind)>,
    ty: TyKind,
) -> String {
    let family = |id: usize| match map_types.get(&id) {
        Some((TyKind::String, TyKind::String)) => "ae_maps",
        Some((TyKind::String, TyKind::Int(IntTy::I64) | TyKind::Float(_))) => "ae_map",
        Some((TyKind::Int(_), TyKind::Float(_))) => "ae_imapf",
        Some((TyKind::Int(_), TyKind::String)) => "ae_imaps",
        Some((TyKind::Int(_), TyKind::Int(IntTy::I64))) => "ae_imap",
        Some(_) => "ae_gmap",
        _ => "ae_map",
    };
    match ty {
        TyKind::MapOf(id) => family(id).to_owned(),
        // A borrowed map is a pointer to the owner's header (ADR-0245): the
        // map calls consume it directly.
        TyKind::MapRef(id) => format!("{} *", family(id)),
        other => c_type_name(other),
    }
}
