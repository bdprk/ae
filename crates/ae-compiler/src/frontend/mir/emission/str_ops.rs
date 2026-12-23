//! String-operand helpers for the chain emitter: call view-release tracking and
//! the two-operand string builtin (`find`/`split`/`contains`/...) reader.
use super::*;
use super::super::{MirOperand, MirPlace, MirRvalue, SourceSpan};
use super::values::field_place_chain;

// Which owned temporaries a call borrows as `&string` views and must release
// after the call. For each call argument that is a `string_view` temporary, the
// view's source is looked up in the statement's own bindings; a source that is
// itself a field read is a borrowed lvalue (no release), anything else (a call
// result, a slice) is an owned temporary released after the call.
pub(super) fn call_view_releases(own: &[(&MirPlace, &MirRvalue)], operands: &[MirOperand]) -> Vec<usize> {
    let mut releases = Vec::new();
    for operand in operands {
        let MirOperand::Place(MirPlace::Temp(view_id, Type::StrView)) = operand else {
            continue;
        };
        let Some(view_rvalue) = own.iter().find_map(|(target, rvalue)| {
            matches!(target, MirPlace::Temp(alias, Type::StrView) if alias == view_id).then_some(*rvalue)
        }) else {
            continue;
        };
        let MirRvalue::Intrinsic("string_view", view_args, _) = view_rvalue else {
            continue;
        };
        let [MirOperand::Place(MirPlace::Temp(src, Type::String))] = view_args.as_slice() else {
            continue;
        };
        let Some(defining) = own.iter().find_map(|(target, rvalue)| {
            matches!(target, MirPlace::Temp(alias, Type::String) if alias == src).then_some(*rvalue)
        }) else {
            continue;
        };
        // A field read is a borrowed lvalue; skip it. Everything else is owned.
        if matches!(defining, MirRvalue::Use(MirOperand::Place(MirPlace::Field(..)))) {
            continue;
        }
        releases.push(*src);
    }
    releases
}

// Build a `str_eq` step: both operands use the read-only string-operand
// classifier (literal materialised + released, view/field borrowed, owned local
// probed). Only the non-negated form is supported here.
pub(super) fn str_eq_builtin(
    own: &[(&MirPlace, &MirRvalue)],
    args: &[MirOperand],
    ret: &Type,
    ty: Type,
    span: SourceSpan,
    negated: bool,
) -> Option<TempExpr> {
    if *ret != ty || ty != Type::Bool {
        return None;
    }
    let [lhs_op, rhs_op] = args else {
        return None;
    };
    let lhs = str_read_operand(own, lhs_op, span.base_line, span.base_col)?;
    let rhs = str_read_operand(own, rhs_op, 0, 0)?;
    if matches!(rhs, StrReadOperand::Owned { .. }) {
        return None;
    }
    Some(TempExpr::StrEq { lhs, rhs, negated })
}

// Build a two-operand string builtin step. The needle operand must be one of
// a literal, a `&string` view, a field view, or an earlier field-alias
// temporary (an owned needle local needs a probe position this span does not
// carry, so it stays on the fallback).
pub(super) fn str_builtin(
    own: &[(&MirPlace, &MirRvalue)],
    args: &[MirOperand],
    ret: &Type,
    ty: Type,
    span: SourceSpan,
    kind: StrBuiltinKind,
) -> Option<TempExpr> {
    if *ret != ty {
        return None;
    }
    let ok = match kind {
        StrBuiltinKind::Find => matches!(ty, Type::Enum(..)),
        StrBuiltinKind::Split => matches!(ty, Type::Vector(_)),
        StrBuiltinKind::Contains | StrBuiltinKind::StartsWith | StrBuiltinKind::EndsWith => {
            ty == Type::Bool
        }
    };
    if !ok {
        return None;
    }
    let [hay_operand, needle_operand] = args else {
        return None;
    };
    if span.line == 0 {
        return None;
    }
    let hay = str_read_operand(own, hay_operand, span.base_line, span.base_col)?;
    // The needle carries no source position of its own, so an owned local is
    // left to the tree emitter.
    let needle = str_read_operand(own, needle_operand, 0, 0)?;
    if matches!(needle, StrReadOperand::Owned { .. }) {
        return None;
    }
    Some(TempExpr::StrBuiltin { kind, ty, hay, needle, line: span.line, col: span.col })
}

// One read-only string operand of a builtin. `probe_line`/`probe_col` are the
// variable occurrence for the owned-local shape; a literal ignores them.
pub(super) fn str_read_operand(
    own: &[(&MirPlace, &MirRvalue)],
    operand: &MirOperand,
    probe_line: usize,
    probe_col: usize,
) -> Option<StrReadOperand> {
    match operand {
        MirOperand::Str(text, line, col) => Some(StrReadOperand::Lit(Rc::clone(text), *line, *col)),
        MirOperand::Place(MirPlace::Local(slot, Type::StrView)) => Some(StrReadOperand::View(*slot)),
        MirOperand::Place(MirPlace::Local(slot, Type::String)) => {
            if probe_line == 0 {
                return None;
            }
            Some(StrReadOperand::Owned { id: *slot, probe_line, probe_col })
        }
        MirOperand::Place(place @ MirPlace::Field(..)) => {
            let (root, base_ty, path, leaf_ty) = field_place_chain(place)?;
            if leaf_ty != Type::String {
                return None;
            }
            Some(StrReadOperand::FieldView { root, base_ty, path })
        }
        // A field-alias temporary an earlier step produced: it writes no C
        // statement, so the builtin borrows the owner's member lvalue.
        MirOperand::Place(MirPlace::Temp(id, Type::String)) => {
            let defining = own.iter().find_map(|(target, rvalue)| {
                matches!(target, MirPlace::Temp(alias, Type::String) if alias == id).then_some(*rvalue)
            })?;
            match defining {
                MirRvalue::Use(MirOperand::Place(MirPlace::Field(..))) => {
                    Some(StrReadOperand::TempView(*id))
                }
                // An owned temporary (a concatenation, a call result, a slice):
                // borrow its buffer and release it after the consumer.
                _ => Some(StrReadOperand::TempOwned(*id)),
            }
        }
        _ => None,
    }
}
