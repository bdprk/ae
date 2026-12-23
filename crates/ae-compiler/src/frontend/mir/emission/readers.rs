//! Single-operator statements (`slice`, `len`, `bytes`, negation) lowered to
//! an intrinsic temporary and the destination local.
use super::*;
use super::values::*;
use super::super::{MirOperand, MirPlace, MirRvalue, SourceSpan};
use crate::frontend::{IntTy, Type};

// `slice(src, start, end)` over an owned string local lowers to a `slice`
// intrinsic temporary followed by the destination local. The probe position
// comes from the source variable occurrence, the slice trap position from the
// slice expression itself (both recorded on the binding at lowering).
// `let t = slice(s, 0, len(s))` over an owned string local: the tree emitter
// probes the slice base, then the len base, computes `ae_str_len`, then slices.
// The lowering pre-reads the length into a temp, so the shape has four bindings:
// len, a length copy, the slice, and the destination local.
pub(super) fn slice_len_reading(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    release_old: bool,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    let [
        (MirPlace::Temp(_, _), MirRvalue::Intrinsic("len", len_args, len_ty)),
        (MirPlace::Temp(_, _), MirRvalue::Use(MirOperand::Place(MirPlace::Temp(_, _)))),
        (MirPlace::Temp(_, _), MirRvalue::Intrinsic("slice", slice_args, slice_ty)),
        (MirPlace::Local(dest, dest_ty), MirRvalue::Use(MirOperand::Place(MirPlace::Temp(_temp, temp_ty)))),
    ] = own
    else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty || *temp_ty != ty || *slice_ty != ty || *len_ty != Type::Int(IntTy::I64) || ty != Type::String {
        return Ok(None);
    }
    let [MirOperand::Place(MirPlace::Local(len_src, Type::String))] = len_args.as_slice() else {
        return Ok(None);
    };
    let [MirOperand::Place(MirPlace::Local(src, Type::String)), start_op, MirOperand::Place(MirPlace::Temp(_, _))] = slice_args.as_slice() else {
        return Ok(None);
    };
    if len_src != src {
        return Ok(None);
    }
    let Some(start) = operand_scalar_value(start_op) else {
        return Ok(None);
    };
    if !matches!(mir_value_type(&start), Type::Int(_)) {
        return Ok(None);
    }
    let len_span = spans.first().copied().unwrap_or_default();
    let slice_span = spans.get(2).copied().unwrap_or_default();
    if len_span.line == 0 || slice_span.line == 0 || len_span.base_line == 0 || slice_span.base_line == 0 {
        return Ok(None);
    }
    Ok(Some(MirStmt::StringSliceLen {
        id,
        declare,
        release_old,
        src: *src,
        slice_probe_line: slice_span.base_line,
        slice_probe_col: slice_span.base_col,
        len_probe_line: len_span.base_line,
        len_probe_col: len_span.base_col,
        start,
        len_line: len_span.line,
        len_col: len_span.col,
        slice_line: slice_span.line,
        slice_col: slice_span.col,
    }))
}

pub(super) fn slice_reading(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    release_old: bool,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    let [(MirPlace::Temp(_, _), MirRvalue::Intrinsic("slice", args, slice_ty)), (MirPlace::Local(dest, dest_ty), MirRvalue::Use(MirOperand::Place(MirPlace::Temp(_temp, temp_ty))))] =
        own
    else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty || *temp_ty != ty || *slice_ty != ty || ty != Type::String {
        return Ok(None);
    }
    let span = spans.first().copied().unwrap_or_default();
    if span.line == 0 {
        return Ok(None);
    }
    // The base is an owned string local (probe the variable occurrence) or a
    // `&string` view (already borrowed; no probe).
    let [MirOperand::Place(MirPlace::Local(src, base_ty)), start_op, end_op] = args.as_slice() else {
        return Ok(None);
    };
    let base_view = match base_ty {
        Type::String => {
            if span.base_line == 0 {
                return Ok(None);
            }
            false
        }
        Type::StrView => true,
        _ => return Ok(None),
    };
    let (Some(start), Some(end)) = (operand_scalar_value(start_op), operand_scalar_value(end_op)) else {
        return Ok(None);
    };
    if !matches!(mir_value_type(&start), Type::Int(_)) || !matches!(mir_value_type(&end), Type::Int(_)) {
        return Ok(None);
    }
    Ok(Some(MirStmt::StringSlice {
        id,
        declare,
        release_old,
        src: *src,
        base_view,
        probe_line: span.base_line,
        probe_col: span.base_col,
        start,
        end,
        line: span.line,
        col: span.col,
    }))
}

// `let n = len(s)` / `n = len(s)` over a container local lowers to a `len`
// intrinsic temporary followed by the destination local. The C emitter
// reproduces the moved-container probe (at the variable's span) and the
// length call (at the `len(...)` span).
// `let n = len(obj.field)` over a vector/map field: the tree emitter inlines
// the owner member into the family `_len` call, with no moved probe and no
// temporary for the field read. The lowering pre-reads the field into a step
// temp, so this shape has three bindings: field read, `len` of that temp, and
// the destination local.
pub(super) fn field_len_reading(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    let [
        (MirPlace::Temp(field_src, _), MirRvalue::Use(MirOperand::Place(field_place @ MirPlace::Field(..)))),
        (MirPlace::Temp(_, _), MirRvalue::Intrinsic("len", args, len_ty)),
        (MirPlace::Local(dest, dest_ty), MirRvalue::Use(MirOperand::Place(MirPlace::Temp(_temp, temp_ty)))),
    ] = own
    else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty || *len_ty != ty || *temp_ty != ty || ty != Type::Int(IntTy::I64) {
        return Ok(None);
    }
    let [MirOperand::Place(MirPlace::Temp(arg, _))] = args.as_slice() else {
        return Ok(None);
    };
    if arg != field_src {
        return Ok(None);
    }
    let Some((root, base_ty, path, leaf_ty)) = field_place_chain(field_place) else {
        return Ok(None);
    };
    if !matches!(leaf_ty, Type::Vector(_) | Type::MapOf(_)) {
        return Ok(None);
    }
    let span = spans.get(1).copied().unwrap_or_default();
    if span.line == 0 {
        return Ok(None);
    }
    Ok(Some(MirStmt::FieldLength {
        id,
        declare,
        leaf_ty,
        root,
        base_ty,
        path,
        line: span.line,
        col: span.col,
    }))
}

pub(super) fn len_reading(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    let [(MirPlace::Temp(_, _), MirRvalue::Intrinsic("len", args, len_ty)), (MirPlace::Local(dest, dest_ty), MirRvalue::Use(MirOperand::Place(MirPlace::Temp(_temp, temp_ty))))] =
        own
    else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty || *temp_ty != ty || *len_ty != ty || ty != Type::Int(IntTy::I64) {
        return Ok(None);
    }
    let span = spans.first().copied().unwrap_or_default();
    if span.line == 0 {
        return Ok(None);
    }
    let [MirOperand::Place(MirPlace::Local(src, base_ty))] = args.as_slice() else {
        return Ok(None);
    };
    if !len_base_supported(*base_ty) || (len_base_probes(*base_ty) && span.base_line == 0) {
        return Ok(None);
    }
    Ok(Some(MirStmt::Length {
        id,
        declare,
        src: *src,
        base_ty: *base_ty,
        probe_line: span.base_line,
        probe_col: span.base_col,
        line: span.line,
        col: span.col,
    }))
}

// `let b = bytes(s)` / `b = bytes(s)` over an owned string local lowers to a
// `bytes` intrinsic temporary (a `Vec[i64]` byte buffer) followed by the
// destination local. The probe uses the source variable's span.
pub(super) fn bytes_reading(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    release_old: bool,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    let [(MirPlace::Temp(_, _), MirRvalue::Intrinsic("bytes", args, bytes_ty)), (MirPlace::Local(dest, dest_ty), MirRvalue::Use(MirOperand::Place(MirPlace::Temp(_temp, temp_ty))))] =
        own
    else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty || *temp_ty != ty || *bytes_ty != ty {
        return Ok(None);
    }
    let Type::Vector(elem) = ty else {
        return Ok(None);
    };
    let span = spans.first().copied().unwrap_or_default();
    if span.line == 0 {
        return Ok(None);
    }
    let [MirOperand::Place(MirPlace::Local(src, base_ty))] = args.as_slice() else {
        return Ok(None);
    };
    let base_view = match base_ty {
        Type::String => {
            if span.base_line == 0 {
                return Ok(None);
            }
            false
        }
        Type::StrView => true,
        _ => return Ok(None),
    };
    Ok(Some(MirStmt::Bytes {
        id,
        declare,
        release_old,
        src: *src,
        elem,
        base_view,
        probe_line: span.base_line,
        probe_col: span.base_col,
        line: span.line,
        col: span.col,
    }))
}

// `let x = -a` / `x = -a` lowers to a `neg` intrinsic temporary followed by
// the destination local. Scalar literal or local operands emit the checked
// negation (or float sign flip) with the negation expression's span.
pub(super) fn negate_reading(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    let [(MirPlace::Temp(_, _), MirRvalue::Intrinsic("neg", args, neg_ty)), (MirPlace::Local(dest, dest_ty), MirRvalue::Use(MirOperand::Place(MirPlace::Temp(_temp, temp_ty))))] =
        own
    else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty || *temp_ty != ty || *neg_ty != ty {
        return Ok(None);
    }
    if !matches!(ty, Type::Int(_) | Type::Float(_)) {
        return Ok(None);
    }
    let span = spans.first().copied().unwrap_or_default();
    if span.line == 0 {
        return Ok(None);
    }
    let [operand] = args.as_slice() else {
        return Ok(None);
    };
    let Some(value) = operand_scalar_value(operand) else {
        return Ok(None);
    };
    if mir_value_type(&value) != ty {
        return Err("internal: inconsistent MIR negation".to_owned());
    }
    Ok(Some(MirStmt::Negate { id, declare, ty, value, line: span.line, col: span.col }))
}
