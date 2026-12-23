//! Temporary value chains: `Step`s (copy, field read, binary, call, and the
//! span-carrying `len`/negation/`bytes`/slice builtins) followed by a final
//! effect over computed temporaries.
use super::*;
use super::values::*;
use super::super::{MirOperand, MirPlace, MirRvalue, SourceSpan};
use crate::frontend::IntTy;

// A sentinel temp id under which a concatenation's result C name is reserved
// when an owned operand is produced by an earlier step. `usize::MAX` cannot
// collide with a real MIR temp id (those are small counters).
const RESERVED_CONCAT_RESULT: usize = usize::MAX;

// Convert every binding into a `Step` in source order; `None` when any
// binding is not a scalar computation the chain emitter owns.
pub(super) fn steps_prefix(bindings: &[(&MirPlace, &MirRvalue)], spans: &[SourceSpan]) -> Option<Vec<MirStmt>> {
    let mut steps = Vec::with_capacity(bindings.len());
    for (index, (target, rvalue)) in bindings.iter().enumerate() {
        let MirPlace::Temp(temp, ty) = target else {
            return None;
        };
        // A string slice over an owned `string` local probes that variable
        // before evaluating its bounds; when an earlier step already computed
        // a bound, emitting the probe with the slice would report in the wrong
        // order, so keep the tree emitter for that shape. A `&string` view or a
        // field alias needs no probe before the bounds, so it is always safe.
        if index > 0
            && let MirRvalue::Intrinsic("slice", args, _) = rvalue
            && matches!(args.first(), Some(MirOperand::Place(MirPlace::Local(_, Type::String))))
        {
            return None;
        }
        let span = spans.get(index).copied().unwrap_or_default();
        let expr = temp_step(bindings, *ty, rvalue, span)?;
        steps.push(MirStmt::Step { temp: *temp, ty: *ty, expr });
    }
    Some(steps)
}

pub(super) fn temp_step(own: &[(&MirPlace, &MirRvalue)], ty: Type, rvalue: &MirRvalue, span: SourceSpan) -> Option<TempExpr> {
    match rvalue {
        MirRvalue::Use(operand) => {
            if let MirOperand::Place(place @ MirPlace::Field(..)) = operand {
                let (root, base_ty, path, leaf_ty) = field_place_chain(place)?;
                if leaf_ty != ty {
                    return None;
                }
                // An owned field read copies into a temporary; a string field
                // is borrowed, so the step only aliases the owner's lvalue and
                // the consumer copies it inline (like the tree emitter).
                if ty == Type::String {
                    return Some(TempExpr::FieldViewAlias { root, base_ty, path });
                }
                return Some(TempExpr::FieldRead { ty, root, base_ty, path });
            }
            // A String temporary copied from an earlier step (`t1 = t0` the
            // lowering inserts for a pushed value) is a pure alias: it writes
            // no C statement and hands the same buffer to the consumer.
            if let MirOperand::Place(MirPlace::Temp(id, Type::String)) = operand
                && ty == Type::String
            {
                return Some(TempExpr::Copy(MirValue::Temp(*id, Type::String)));
            }
            let value = operand_scalar_value(operand)?;
            if mir_value_type(&value) != ty {
                return None;
            }
            Some(TempExpr::Copy(value))
        }
        MirRvalue::Binary(lhs_op, op, rhs_op, result_ty, line, col) => {
            if *result_ty != ty {
                return None;
            }
            let (Some(operand_ty), Some(lhs), Some(rhs)) = (
                operand_scalar_type(lhs_op),
                operand_scalar_value(lhs_op),
                operand_scalar_value(rhs_op),
            ) else {
                return None;
            };
            if operand_scalar_type(rhs_op) != Some(operand_ty) {
                return None;
            }
            Some(TempExpr::Binary { ty, lhs, op: op.clone(), rhs, line: *line, col: *col })
        }
        // An empty vector literal (`vec[]`) as an aggregate field or a value:
        // the tree emitter writes a fresh family `_new` temporary.
        MirRvalue::VecNew(elements, vec_ty, elem_ty, line, col) => {
            if !elements.is_empty() || *vec_ty != ty {
                return None;
            }
            if !matches!(ty, Type::Vector(_)) {
                return None;
            }
            Some(TempExpr::EmptyVec { ty: *vec_ty, elem_ty: *elem_ty, line: *line, col: *col })
        }
        // A unit-returning call produces no C value; the tree emitter writes
        // it as a bare statement, so it stays on the fallback.
        MirRvalue::Call(fn_id, args, ret) => {
            if *ret != ty || ty == Type::Unit {
                return None;
            }
            let view_releases = call_view_releases(own, args);
            let args = args.iter().map(call_arg).collect::<Option<Vec<_>>>()?;
            Some(TempExpr::Call { ty, callee: CallCallee::Function(*fn_id), args, view_releases })
        }
        MirRvalue::FnCall(fn_id, args, ret) => {
            if *ret != ty || ty == Type::Unit {
                return None;
            }
            let view_releases = call_view_releases(own, args);
            let args = args.iter().map(call_arg).collect::<Option<Vec<_>>>()?;
            Some(TempExpr::Call { ty, callee: CallCallee::Closure(*fn_id), args, view_releases })
        }
        // A generic vector element read (`xs[i]`): the receiver's moved
        // sentinel is probed at the read's span and the element is fetched
        // through `ae_gvec_at`.
        MirRvalue::Intrinsic("index", args, ret) => {
            let [MirOperand::Place(MirPlace::Local(src, recv_ty)), index_op] = args.as_slice() else {
                return None;
            };
            if *ret != ty || span.line == 0 {
                return None;
            }
            if !matches!(recv_ty, Type::Vector(_) | Type::VectorRef(_)) {
                return None;
            }
            let index = operand_scalar_value(index_op)?;
            if mir_value_type(&index) != Type::Int(IntTy::I64) {
                return None;
            }
            Some(TempExpr::VecIndex {
                src: *src,
                recv_ty: *recv_ty,
                index,
                line: span.line,
                col: span.col,
            })
        }
        // `string_view(s)` from a `&string` argument: the tree emitter probes
        // the moved string at the variable occurrence and passes `AE_VIEW(v)`
        // inline (no C temporary).
        MirRvalue::Intrinsic("string_view", args, ret) => {
            if *ret != ty || ty != Type::StrView {
                return None;
            }
            let [operand] = args.as_slice() else {
                return None;
            };
            match operand {
                // A `&string` view of an owned `string` local: probe at the
                // variable occurrence.
                MirOperand::Place(MirPlace::Local(src, Type::String)) => {
                    if span.line == 0 {
                        return None;
                    }
                    Some(TempExpr::StringView { src: *src, probe_line: span.line, probe_col: span.col })
                }
                // A view of a string an earlier step produced: a field read is a
                // borrowed lvalue (no probe, no release); an owned temporary (a
                // call result, a slice) is borrowed and released after the call.
                MirOperand::Place(MirPlace::Temp(id, Type::String)) => {
                    let defining = own.iter().find_map(|(target, rvalue)| {
                        matches!(target, MirPlace::Temp(alias, Type::String) if alias == id).then_some(*rvalue)
                    })?;
                    match defining {
                        MirRvalue::Use(MirOperand::Place(MirPlace::Field(..))) => {
                            Some(TempExpr::StringViewAlias { src: *id })
                        }
                        _ => Some(TempExpr::StringViewOwned { src: *id }),
                    }
                }
                // A string literal view materialises its own buffer; the
                // release-after-call shape stays on the tree emitter for now.
                _ => None,
            }
        }
        MirRvalue::Intrinsic("not", args, ret) => {
            let [operand] = args.as_slice() else {
                return None;
            };
            if *ret != ty || ty != Type::Bool {
                return None;
            }
            let value = operand_scalar_value(operand)?;
            if mir_value_type(&value) != Type::Bool {
                return None;
            }
            Some(TempExpr::Not { value })
        }
        // A scalar conversion: `from` is the operand's type and `to` is the
        // intrinsic's result type, so the checked helper and its trap span
        // come out identical to the tree emitter.
        MirRvalue::Intrinsic("scalar_cast", args, ret) => {
            let [operand] = args.as_slice() else {
                return None;
            };
            if *ret != ty || span.line == 0 {
                return None;
            }
            let from = operand_scalar_type(operand)?;
            let value = operand_scalar_value(operand)?;
            if !matches!(*ret, Type::Int(_) | Type::Float(_) | Type::Char)
                || !matches!(from, Type::Int(_) | Type::Float(_) | Type::Char)
            {
                return None;
            }
            Some(TempExpr::ScalarCast { from, to: *ret, value, line: span.line, col: span.col })
        }
        // `to_string(x)` (int, char, bool) or `float_to_string(x)`: an owned
        // string temporary rendered with the tree emitter's helper.
        MirRvalue::Intrinsic("to_string" | "float_to_string", args, ret) => {
            let [operand] = args.as_slice() else {
                return None;
            };
            if *ret != ty || ty != Type::String || span.line == 0 {
                return None;
            }
            let from = operand_scalar_type(operand)?;
            let value = operand_scalar_value(operand)?;
            if mir_value_type(&value) != from {
                return None;
            }
            Some(TempExpr::ToString { from, value, line: span.line, col: span.col })
        }
        // `trim(s)`: an owned string temporary; a `&string` view needs no probe.
        MirRvalue::Intrinsic("trim", args, ret) => {
            let [operand] = args.as_slice() else {
                return None;
            };
            if *ret != ty || ty != Type::String || span.line == 0 {
                return None;
            }
            let MirOperand::Place(MirPlace::Local(src, base_ty)) = operand else {
                return None;
            };
            let base_view = match base_ty {
                Type::String => {
                    if span.base_line == 0 {
                        return None;
                    }
                    false
                }
                Type::StrView => true,
                _ => return None,
            };
            Some(TempExpr::Trim {
                src: *src,
                base_view,
                probe_line: span.base_line,
                probe_col: span.base_col,
                line: span.line,
                col: span.col,
            })
        }
        // The two-operand string builtins share the tree emitter's shape: a
        // literal operand materialises an owned `ae_str_from` temporary (and is
        // released after the call), a `&string` view is borrowed, a field is a
        // borrowed lvalue, and an owned `string` local is probed first.
        MirRvalue::Intrinsic("find", args, ret) => {
            str_builtin(own, args, ret, ty, span, StrBuiltinKind::Find)
        }
        MirRvalue::Intrinsic("split", args, ret) => {
            str_builtin(own, args, ret, ty, span, StrBuiltinKind::Split)
        }
        MirRvalue::Intrinsic("contains", args, ret) => {
            str_builtin(own, args, ret, ty, span, StrBuiltinKind::Contains)
        }
        MirRvalue::Intrinsic("starts_with", args, ret) => {
            str_builtin(own, args, ret, ty, span, StrBuiltinKind::StartsWith)
        }
        MirRvalue::Intrinsic("ends_with", args, ret) => {
            str_builtin(own, args, ret, ty, span, StrBuiltinKind::EndsWith)
        }
        // `parse_int(s)`: an owned IntResult temporary; a literal operand
        // materialises and is released after the call.
        MirRvalue::Intrinsic("parse_int", args, ret) => {
            if *ret != ty || !matches!(ty, Type::Enum(..)) || span.line == 0 {
                return None;
            }
            let [operand] = args.as_slice() else {
                return None;
            };
            let operand = str_read_operand(own, operand, span.base_line, span.base_col)?;
            Some(TempExpr::ParseInt { operand, ty, line: span.line, col: span.col })
        }
        MirRvalue::Intrinsic("neg", args, ret) => {
            let [operand] = args.as_slice() else {
                return None;
            };
            if *ret != ty || !matches!(ty, Type::Int(_) | Type::Float(_)) || span.line == 0 {
                return None;
            }
            let value = operand_scalar_value(operand)?;
            if mir_value_type(&value) != ty {
                return None;
            }
            Some(TempExpr::Negate { ty, value, line: span.line, col: span.col })
        }
        MirRvalue::Intrinsic("len", args, ret) => {
            if *ret != ty || ty != Type::Int(IntTy::I64) || span.line == 0 {
                return None;
            }
            let [operand] = args.as_slice() else {
                return None;
            };
            // `len(x)` where `x` is a string an earlier step already aliased
            // (a string field read or a call result): the tree emitter
            // measures the alias inline with no moved probe and no extra
            // temporary.
            if let MirOperand::Place(MirPlace::Temp(src, Type::String)) = operand {
                return Some(TempExpr::AliasLength { src: *src, line: span.line, col: span.col });
            }
            let MirOperand::Place(MirPlace::Local(src, base_ty)) = operand else {
                return None;
            };
            if !len_base_supported(*base_ty) {
                return None;
            }
            if len_base_probes(*base_ty) && span.base_line == 0 {
                return None;
            }
            Some(TempExpr::Length {
                src: *src,
                base_ty: *base_ty,
                probe_line: span.base_line,
                probe_col: span.base_col,
                line: span.line,
                col: span.col,
            })
        }
        MirRvalue::Intrinsic("bytes", args, ret) => {
            let Type::Vector(elem) = ty else {
                return None;
            };
            if *ret != ty || span.line == 0 {
                return None;
            }
            let [operand] = args.as_slice() else {
                return None;
            };
            // `bytes(x)` where `x` is a field view (or similar) an earlier step
            // aliased: copy the alias inline with no moved probe.
            if let MirOperand::Place(MirPlace::Temp(src, Type::String)) = operand {
                let alias = own.iter().any(|(target, rvalue)| {
                    matches!(
                        (target, rvalue),
                        (MirPlace::Temp(alias, Type::String),
                         MirRvalue::Use(MirOperand::Place(MirPlace::Field(..)))) if *alias == *src
                    )
                });
                if !alias {
                    return None;
                }
                return Some(TempExpr::BytesAlias { src: *src, elem, line: span.line, col: span.col });
            }
            let MirOperand::Place(MirPlace::Local(src, base_ty)) = operand else {
                return None;
            };
            let base_view = match base_ty {
                Type::String => {
                    if span.base_line == 0 {
                        return None;
                    }
                    false
                }
                Type::StrView => true,
                _ => return None,
            };
            Some(TempExpr::Bytes {
                src: *src,
                elem,
                base_view,
                probe_line: span.base_line,
                probe_col: span.base_col,
                line: span.line,
                col: span.col,
            })
        }
        MirRvalue::Intrinsic("slice", args, ret) => {
            if *ret != ty || ty != Type::String || span.line == 0 {
                return None;
            }
            let [base_op, start_op, end_op] = args.as_slice() else {
                return None;
            };
            // `slice(field, ...)` where the base is a string a step aliased:
            // slice the alias with no moved probe.
            if let MirOperand::Place(MirPlace::Temp(src, Type::String)) = base_op {
                let alias = own.iter().any(|(target, rvalue)| {
                    matches!(
                        (target, rvalue),
                        (MirPlace::Temp(alias, Type::String),
                         MirRvalue::Use(MirOperand::Place(MirPlace::Field(..)))) if *alias == *src
                    )
                });
                if !alias {
                    return None;
                }
                let start = operand_scalar_value(start_op)?;
                let end = operand_scalar_value(end_op)?;
                if !matches!(mir_value_type(&start), Type::Int(_)) || !matches!(mir_value_type(&end), Type::Int(_)) {
                    return None;
                }
                return Some(TempExpr::StringSliceAlias { src: *src, start, end, line: span.line, col: span.col });
            }
            let MirOperand::Place(MirPlace::Local(src, base_ty)) = base_op else {
                return None;
            };
            let base_view = match base_ty {
                Type::String => {
                    if span.base_line == 0 {
                        return None;
                    }
                    false
                }
                Type::StrView => true,
                _ => return None,
            };
            let start = operand_scalar_value(start_op)?;
            let end = operand_scalar_value(end_op)?;
            if !matches!(mir_value_type(&start), Type::Int(_)) || !matches!(mir_value_type(&end), Type::Int(_)) {
                return None;
            }
            Some(TempExpr::StringSlice {
                src: *src,
                base_view,
                probe_line: span.base_line,
                probe_col: span.base_col,
                start,
                end,
                line: span.line,
                col: span.col,
            })
        }
        // A struct literal built as a value (`take(O { n: 1 })`): the tree
        // emitter writes the aggregate into a temporary after materialising
        // each string literal field, then activates the layout. Fields that
        // would move an owned local carry forfeits whose position differs, so
        // those shapes keep the tree emitter (`aggregate_fields` never returns
        // a moved field).
        MirRvalue::Aggregate(sid, fields) if ty == Type::Struct(*sid) => {
            let fields = aggregate_fields(fields)?;
            Some(TempExpr::Aggregate { ty, sid: *sid, fields })
        }
        MirRvalue::AdtAggregate(_, eid, vidx, fields) if matches!(ty, Type::Enum(_, e) if e == *eid) => {
            let fields = aggregate_fields(fields)?;
            Some(TempExpr::Variant { ty, eid: *eid, vidx: *vidx, fields })
        }
        _ => None,
    }
}

// A statement with several bindings: emit each temporary in source order and
// then the destination's final effect over locals and computed temporaries.
// Span-carrying forms (`len`, negation, slices, bytes) are handled by their
// own readers before this runs.
pub(super) fn chain_effect(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    release_old: bool,
    block: usize,
) -> Result<Option<MirStmt>, String> {
    let Some((MirPlace::Local(dest, dest_ty), last)) = own.last() else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty {
        return Err(format!("internal: inconsistent MIR chain destination in block {block}"));
    }
    let Some(mut steps) = steps_prefix(&own[..own.len() - 1], &spans[..spans.len() - 1]) else {
        return Ok(None);
    };
    let final_effect = match last {
        MirRvalue::Use(operand) => {
            if let MirOperand::Place(place @ MirPlace::Field(..)) = operand {
                let Some((root, base_ty, path, leaf_ty)) = field_place_chain(place) else {
                    return Ok(None);
                };
                if leaf_ty != ty {
                    return Err(format!("internal: inconsistent MIR field read in block {block}"));
                }
                MirStmt::FieldRead { id, declare, ty, root, base_ty, path }
            } else {
                // A computed temporary of the destination's type (e.g. a
                // string slice or bytes buffer) stores directly; an owned
                // overwrite must release the old value first, which this
                // effect does not carry, so that shape stays on the fallback.
                let value = match operand {
                    MirOperand::Place(MirPlace::Temp(k, k_ty)) if *k_ty == ty => MirValue::Temp(*k, *k_ty),
                    _ => {
                        let Some(value) = operand_scalar_value(operand) else {
                            return Ok(None);
                        };
                        if !scalar_copy_type(ty) {
                            return Ok(None);
                        }
                        value
                    }
                };
                if mir_value_type(&value) != ty {
                    return Err(format!("internal: inconsistent MIR value in block {block}"));
                }
                if !declare && release_old && !scalar_copy_type(ty) {
                    return Ok(None);
                }
                if declare {
                    MirStmt::Declare { id, ty, value }
                } else {
                    MirStmt::Assign { id, value }
                }
            }
        }
        // A string concatenation whose operands are a literal, a field-view
        // alias, a borrowed view, or an owned temporary an earlier step made
        // (a call result or a slice). The tree emitter reserves the result
        // temporary *before* the operand steps, so when an operand is such an
        // owned temporary a `ReserveTemp` step is prepended and the result name
        // is drawn from it.
        MirRvalue::Binary(lhs_op, Kind::Plus, rhs_op, result_ty, line, col) if *result_ty == Type::String => {
            let (Some(lhs), Some(rhs)) = (
                chain_str_operand(own, lhs_op),
                chain_str_operand(own, rhs_op),
            ) else {
                return Ok(None);
            };
            if matches!((&lhs, &rhs), (StrOperand::Lit(_), StrOperand::Lit(_))) {
                return Ok(None);
            }
            let owned = matches!(lhs, StrOperand::TempOwned(_)) || matches!(rhs, StrOperand::TempOwned(_));
            let result_id = if owned {
                let reserved = RESERVED_CONCAT_RESULT;
                steps.insert(0, MirStmt::ReserveTemp { temp: reserved });
                Some(reserved)
            } else {
                None
            };
            MirStmt::StrConcat {
                id,
                declare,
                release_old,
                lhs,
                rhs,
                result_id,
                line: *line,
                col: *col,
            }
        }
        MirRvalue::Binary(lhs_op, op, rhs_op, result_ty, line, col) => {
            if *result_ty != ty {
                return Err(format!("internal: inconsistent MIR binary in block {block}"));
            }
            let (Some(operand_ty), Some(lhs), Some(rhs)) = (
                operand_scalar_type(lhs_op),
                operand_scalar_value(lhs_op),
                operand_scalar_value(rhs_op),
            ) else {
                return Ok(None);
            };
            if operand_scalar_type(rhs_op) != Some(operand_ty) {
                return Err(format!("internal: inconsistent MIR binary in block {block}"));
            }
            MirStmt::Binary { id, declare, ty, lhs, op: op.clone(), rhs, line: *line, col: *col }
        }
        MirRvalue::Call(fn_id, args, ret) | MirRvalue::FnCall(fn_id, args, ret) => {
            if *ret != ty {
                return Err(format!("internal: inconsistent MIR call in block {block}"));
            }
            if ty == Type::Unit {
                return Ok(None);
            }
            let callee = if matches!(last, MirRvalue::Call(..)) {
                CallCallee::Function(*fn_id)
            } else {
                CallCallee::Closure(*fn_id)
            };
            let operands = args;
            let view_releases = call_view_releases(own, operands);
            let Some(args) = operands.iter().map(call_arg).collect::<Option<Vec<_>>>() else {
                return Ok(None);
            };
            MirStmt::Call { id, declare, ty, callee, args, view_releases }
        }
        _ => return Ok(None),
    };
    steps.push(final_effect);
    Ok(Some(MirStmt::Seq(steps)))
}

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

// Build a two-operand string builtin step. The needle operand must be one of
// a literal, a `&string` view, a field view, or an earlier field-alias
// temporary (an owned needle local needs a probe position this span does not
// carry, so it stays on the fallback).
fn str_builtin(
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
fn str_read_operand(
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
                _ => None,
            }
        }
        _ => None,
    }
}

// A concatenation operand from MIR alone: a literal, a borrowed view local, a
// string field place, or the alias of a field-view step. An owned string local
// needs the AST variable position for its moved probe, so that shape keeps the
// tree emitter.
fn chain_str_operand(own: &[(&MirPlace, &MirRvalue)], operand: &MirOperand) -> Option<StrOperand> {
    match operand {
        MirOperand::Str(text, _, _) => Some(StrOperand::Lit(Rc::clone(text))),
        MirOperand::Place(MirPlace::Local(slot, Type::StrView)) => Some(StrOperand::View(*slot)),
        // A temporary an earlier chain step produced. Only a field-view alias
        // reproduces the tree emitter's shape: it writes no C statement, so the
        // concatenation copies the member lvalue in place. An owned temporary
        // (a call result) is consumed by `ae_str_cat`, but the tree emitter
        // numbers the result temporary *before* its operands while a chain
        // numbers its steps in order, so that shape keeps the tree emitter.
        MirOperand::Place(MirPlace::Temp(id, Type::String)) => {
            let defining = own.iter().find_map(|(target, rvalue)| {
                matches!(target, MirPlace::Temp(alias, Type::String) if alias == id).then_some(*rvalue)
            })?;
            match defining {
                // A field-view alias writes no C statement; the concatenation
                // copies the member lvalue in place.
                MirRvalue::Use(MirOperand::Place(MirPlace::Field(..))) => {
                    Some(StrOperand::TempView(*id))
                }
                // An owned temporary (a call result or a slice) is consumed by
                // `ae_str_cat` as-is; its C number is reserved ahead of it.
                MirRvalue::Call(..) | MirRvalue::FnCall(..) => Some(StrOperand::TempOwned(*id)),
                MirRvalue::Intrinsic("slice", ..) => Some(StrOperand::TempOwned(*id)),
                _ => None,
            }
        }
        MirOperand::Place(place @ MirPlace::Field(..)) => {
            let (root, base_ty, path, leaf_ty) = field_place_chain(place)?;
            if leaf_ty != Type::String {
                return None;
            }
            Some(StrOperand::FieldView { root, base_ty, path })
        }
        _ => None,
    }
}
