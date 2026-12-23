//! Statement-level call helpers.
use super::*;
use super::values::{call_arg, call_arg_with_ast, field_place_chain, operand_scalar_value, scalar_copy_type, mir_value_type};
use super::super::{Expr, MirOperand, MirPlace, MirRvalue, SourceSpan};
use super::chains::steps_prefix;

// A unit-returning call written as a statement (its result is discarded):
// render as the tree emitter's bare `callee(args);`, preceded by any operand
// step temporaries and followed by the call's view-temp releases and forfeits.
pub(super) fn unit_call_effect(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    expr: &Expr,
    ty: Type,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    let Some((MirPlace::Local(_, dest_ty), rvalue)) = own.last() else {
        return Ok(None);
    };
    if *dest_ty != Type::Unit
        && ty != Type::Unit
    {
        return Ok(None);
    }
    let (MirRvalue::Call(fn_id, call_args, ret) | MirRvalue::FnCall(fn_id, call_args, ret)) = rvalue else {
        return Ok(None);
    };
    if *ret != Type::Unit {
        return Ok(None);
    }
    let callee = if matches!(rvalue, MirRvalue::Call(..)) { CallCallee::Function(*fn_id) } else { CallCallee::Closure(*fn_id) };
    let ast_args = match expr {
        Expr::Call(_, args, _) | Expr::FnCall(_, args, _, _) => Some(args.as_slice()),
        _ => None,
    };
    let mut args = Vec::with_capacity(call_args.len());
    for (index, operand) in call_args.iter().enumerate() {
        let classified = match ast_args.and_then(|a| a.get(index)) {
            Some(ast) => call_arg_with_ast(ast, operand),
            None => call_arg(operand),
        };
        let Some(value) = classified else { return Ok(None); };
        args.push(value);
    }
    let view_releases = super::str_ops::call_view_releases(own, call_args);
    let mut steps = if own.len() > 1 {
        let Some(steps) = steps_prefix(&own[..own.len() - 1], &spans[..spans.len() - 1]) else { return Ok(None); };
        steps
    } else { Vec::new() };
    steps.push(MirStmt::CallUnit { callee, args, view_releases });
    Ok(Some(if steps.len() == 1 { steps.pop().unwrap() } else { MirStmt::Seq(steps) }))
}

// `push(obj.field, value)` into a struct's vector field. Handles the clean
// value shapes the tree emitter renders directly: a scalar value for a scalar
// element, a string literal, an owned string local move, or a borrowed
// `&string` view. Every other value shape keeps the tree emitter.
pub(super) fn vec_push_field_effect(
    own: &[(&MirPlace, &MirRvalue)],
    _spans: &[SourceSpan],
    stmt_id: usize,
    elem_ty: Type,
    str_view: bool,
    value_expr: &Expr,
    line: usize,
    col: usize,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    // Only the single-binding shape is handled: a computed value arrives as a
    // preceding chain step this reader does not run, so keep it on the tree.
    if own.len() > 1 {
        return Ok(None);
    }
    let Some((_, MirRvalue::Intrinsic("push_field", args, _))) = own.last() else {
        return Ok(None);
    };
    let [MirOperand::Place(field_place @ MirPlace::Field(..)), value] = args.as_slice() else {
        return Ok(None);
    };
    let Some((root, base_ty, path, _leaf)) = field_place_chain(field_place) else {
        return Ok(None);
    };
    if root != stmt_id {
        return Ok(None);
    }
    if elem_ty == Type::String {
        match (value_expr, value) {
            (Expr::StrLit(expected, tl, tc), MirOperand::Str(text, l, c))
                if expected == text.as_ref() && *tl == *l && *tc == *c && !str_view =>
            {
                return Ok(Some(MirStmt::PushFieldStr {
                    id: root, path, base_ty, text: Rc::clone(text), text_line: *l, text_col: *c, line, col,
                }));
            }
            (Expr::Variable(slot, Type::String, pl, pc), MirOperand::Place(MirPlace::Local(src, Type::String)))
                if slot == src && !str_view =>
            {
                return Ok(Some(MirStmt::PushFieldStrMove {
                    id: root, path, base_ty, src: *src, probe_line: *pl, probe_col: *pc, line, col,
                }));
            }
            (Expr::Variable(slot, Type::StrView, ..), MirOperand::Place(MirPlace::Local(src, Type::StrView)))
                if slot == src =>
            {
                return Ok(Some(MirStmt::PushFieldStrView { id: root, path, base_ty, src: *src, line, col }));
            }
            _ => return Ok(None),
        }
    }
    if !scalar_copy_type(elem_ty) {
        return Ok(None);
    }
    let Some(value) = operand_scalar_value(value) else {
        return Ok(None);
    };
    if mir_value_type(&value) != elem_ty {
        return Ok(None);
    }
    Ok(Some(MirStmt::PushFieldScalar { id: root, path, base_ty, elem_ty, value, line, col }))
}

// `obj.field[i]`: a vector-element read through a struct's vector field. Handles
// the index being a scalar value (local/literal) or a field read (materialised
// first), matching the tree emitter's `ae_gvec_at(&(member), idx, ...)`.
pub(super) fn field_index_effect(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    // An owned `String` destination needs a copy the tree emitter expresses as
    // an owned shape; keep that on the tree. Scalar and `&string` view reads
    // (the element borrowed) are handled here.
    if ty == Type::String {
        return Ok(None);
    }
    let Some((MirPlace::Local(dest, dest_ty), last)) = own.last() else { return Ok(None); };
    if *dest != id || *dest_ty != ty {
        return Ok(None);
    }
    let MirRvalue::Use(MirOperand::Place(MirPlace::Temp(_, _))) = last else { return Ok(None); };
    let idx_pos = own.len() - 2;
    let Some((MirPlace::Temp(_, _), MirRvalue::Intrinsic("index_of", index_args, _))) = own.get(idx_pos) else {
        return Ok(None);
    };
    let [MirOperand::Place(MirPlace::Temp(base_id, _)), index_op] = index_args.as_slice() else {
        return Ok(None);
    };
    // Base field read is the first binding and must produce `base_id`.
    let Some((MirPlace::Temp(base_bind, _), MirRvalue::Use(MirOperand::Place(base_fp @ MirPlace::Field(..))))) = own.first() else {
        return Ok(None);
    };
    if base_bind != base_id {
        return Ok(None);
    }
    let Some((root, base_ty, path, leaf)) = field_place_chain(base_fp) else { return Ok(None); };
    if !matches!(leaf, Type::Vector(_)) { return Ok(None); }
    // A string element reads as a `&string` view; every other element reads as
    // its own scalar/owned type.
    let elem_ty = if ty == Type::StrView { Type::String } else { ty };
    let span = spans.get(idx_pos).copied().unwrap_or_default();
    if span.line == 0 {
        return Ok(None);
    }
    let (index, index_field) = match index_op {
        MirOperand::Place(MirPlace::Temp(idx_id, _)) if own.len() >= 4 => {
            let Some((MirPlace::Temp(iidx, _), MirRvalue::Use(MirOperand::Place(ifp @ MirPlace::Field(..))))) = own.get(1) else {
                return Ok(None);
            };
            if iidx != idx_id {
                return Ok(None);
            }
            let Some((ir, ib, ipath, _)) = field_place_chain(ifp) else { return Ok(None); };
            (MirValue::Int(0), Some((ir, ib, ipath)))
        }
        other => match operand_scalar_value(other) {
            Some(v) => (v, None),
            None => return Ok(None),
        },
    };
    Ok(Some(MirStmt::FieldIndexRead {
        id, declare, ty, root, base_ty, path, elem_ty, index, index_field, line: span.line, col: span.col,
    }))
}
