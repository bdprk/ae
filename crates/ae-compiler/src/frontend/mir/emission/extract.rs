//! Per-statement effect extraction and the fallback report.
use super::*;
use super::chains::*;
use super::readers::*;
use super::values::*;
use super::super::{CfgTerminator, MirBlock, MirOperand, MirPlace, MirRvalue, SourceSpan, Statement, Type};
use crate::frontend::{Expr, IntTy, Printed};
use std::rc::Rc;

// Statement shapes that still reach the C backend through the structured
// tree fallback. `AE_MIR_FALLBACK_REPORT=1` prints one line per occurrence so
// the pure-MIR convergence (constitution section 4) can be tracked by count.
fn statement_kind(stmt: &Statement) -> &'static str {
    match stmt {
        Statement::Return(..) => "Return",
        Statement::ReturnField { .. } => "ReturnField",
        Statement::Declare(..) => "Declare",
        Statement::DeclareFromField { .. } => "DeclareFromField",
        Statement::DeclareFromElement { .. } => "DeclareFromElement",
        Statement::Array(..) => "Array",
        Statement::Assign(..) => "Assign",
        Statement::AssignFromField { .. } => "AssignFromField",
        Statement::Store(..) => "Store",
        Statement::Sort(..) => "Sort",
        Statement::Reverse(..) => "Reverse",
        Statement::VecSwap(..) => "VecSwap",
        Statement::VecInsert(..) => "VecInsert",
        Statement::VecRemoveAt(..) => "VecRemoveAt",
        Statement::StrVecPush(..) => "StrVecPush",
        Statement::StrVecPop(..) => "StrVecPop",
        Statement::StrVecStore(..) => "StrVecStore",
        Statement::GVecPush(..) => "GVecPush",
        Statement::GVecPop(..) => "GVecPop",
        Statement::GVecStore(..) => "GVecStore",
        Statement::SliceStore(..) => "SliceStore",
        Statement::FieldStore(..) => "FieldStore",
        Statement::Print(..) => "Print",
        Statement::Assert(..) => "Assert",
        Statement::If(..) => "If",
        Statement::While(..) => "While",
        Statement::For(..) => "For",
        Statement::ForTokens(..) => "ForTokens",
        Statement::ResetTokens(..) => "ResetTokens",
        Statement::AdvanceTokens(..) => "AdvanceTokens",
        Statement::Match(..) => "Match",
        Statement::BindPayload(..) => "BindPayload",
        Statement::TakePropagationPayload(..) => "TakePropagationPayload",
        Statement::MapPut(..) => "MapPut",
        Statement::Propagate(..) => "Propagate",
        Statement::Break => "Break",
        Statement::Continue(..) => "Continue",
        Statement::Exit(..) => "Exit",
        Statement::Frees(..) => "Frees",
        Statement::Unsafe(..) => "Unsafe",
        Statement::PtrStore(..) => "PtrStore",
        Statement::AtomicStore(..) => "AtomicStore",
        Statement::SharedSet(..) => "SharedSet",
        Statement::ChanClose(..) => "ChanClose",
        Statement::TaskSpawn(..) => "TaskSpawn",
        Statement::TaskYield => "TaskYield",
        Statement::ScopeSpawn(..) => "ScopeSpawn",
        Statement::PoolSpawn(..) => "PoolSpawn",
        Statement::VecPushField(..) => "VecPushField",
        Statement::VecPopField(..) => "VecPopField",
        Statement::VecStoreField(..) => "VecStoreField",
        Statement::VecSortField(..) => "VecSortField",
    }
}

// Coarse source shape of a value-producing statement, so the fallback report
// says which construct still needs a MIR effect.
fn expr_kind(expr: &Expr) -> &'static str {
    match expr {
        Expr::Number(_) => "Number",
        Expr::FloatLit(_) => "FloatLit",
        Expr::BoolLit(_) => "BoolLit",
        Expr::CharLit(_) => "CharLit",
        Expr::StrLit(..) => "StrLit",
        Expr::Variable(..) => "Variable",
        Expr::Binary(..) => "Binary",
        Expr::Call(..) => "Call",
        Expr::FnCall(..) => "FnCall",
        Expr::Field(..) => "Field",
        Expr::StructLit(..) => "StructLit",
        Expr::EnumLit(..) => "EnumLit",
        Expr::VecLit(..) => "VecLit",
        Expr::Index(..) => "Index",
        Expr::VecIndex(..) => "VecIndex",
        _ => "Other",
    }
}

fn report_fallback(stmt: &Statement) {
    if std::env::var_os("AE_MIR_FALLBACK_REPORT").is_none() {
        return;
    }
    let detail = match stmt {
        Statement::Declare(_, expr) | Statement::Assign(_, expr, _) | Statement::Print(Printed::Expr(expr)) => {
            let kind = expr_kind(expr);
            if kind == "Other" {
                // Name the concrete expression variant for the remaining bulk.
                let text = format!("{expr:?}");
                text.split(|c| c == '(' || c == ' ' || c == '{').next().unwrap_or("Other").to_owned()
            } else {
                kind.to_owned()
            }
        }
        _ => String::new(),
    };
    if detail.is_empty() {
        eprintln!("MIR_FALLBACK {}", statement_kind(stmt));
    } else {
        eprintln!("MIR_FALLBACK {}:{}", statement_kind(stmt), detail);
    }
}

// Build the MIR effect of one statement from that statement's own bindings
// only. `Ok(None)` keeps the statement on the structured-tree fallback; a
// binding shape that contradicts the statement is an internal inconsistency.
fn extract_effect(
    stmt: &Statement,
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    block: usize,
) -> Result<Option<MirStmt>, String> {
    match stmt {
        Statement::Print(Printed::Text(expected)) => {
            let mismatch = || format!("internal: inconsistent MIR print in block {block}");
            let [(MirPlace::Temp(_, _), MirRvalue::Intrinsic("print", operands, Type::Int(IntTy::I64)))] = own else {
                return Err(mismatch());
            };
            let [MirOperand::Str(text, 0, 0)] = operands.as_slice() else {
                return Err(mismatch());
            };
            if text.as_ref() != expected.as_str() {
                return Err(mismatch());
            }
            Ok(Some(MirStmt::PrintText(Rc::clone(text))))
        }
        Statement::Print(Printed::Expr(expr @ (Expr::Number(_) | Expr::BoolLit(_) | Expr::CharLit(_)))) => {
            let mismatch = || format!("internal: inconsistent MIR print_scalar in block {block}");
            let [(MirPlace::Temp(_, target), MirRvalue::Intrinsic("print_scalar", args, ty))] = own else {
                return Err(mismatch());
            };
            if target != ty {
                return Err(mismatch());
            }
            let effect = match (expr, args.as_slice(), ty) {
                (Expr::Number(n), [MirOperand::Int(v)], Type::Int(IntTy::I64)) if n == v => MirStmt::PrintInt(*v),
                (Expr::BoolLit(b), [MirOperand::Bool(v)], Type::Bool) if b == v => MirStmt::PrintBool(*v),
                (Expr::CharLit(c), [MirOperand::Char(v)], Type::Char) if c == v => MirStmt::PrintChar(*v),
                _ => return Err(mismatch()),
            };
            Ok(Some(effect))
        }
        // A non-literal print: the last binding is the `print_value` effect
        // over its operand. A scalar literal or scalar local with no
        // preceding temporaries emits the print from MIR; everything else
        // keeps the tree emitter.
        Statement::Print(Printed::Expr(_)) => {
            let Some((MirPlace::Temp(_, target), MirRvalue::Intrinsic("print_value", args, ty)))
                = own.last() else {
                return Err(format!("internal: inconsistent MIR print_value in block {block}"));
            };
            let [operand] = args.as_slice() else {
                return Err(format!("internal: inconsistent MIR print_value in block {block}"));
            };
            if target != ty {
                return Err(format!("internal: inconsistent MIR print_value in block {block}"));
            }
            if own.len() > 1 {
                let Some(value) = operand_scalar_value(operand) else {
                    return Ok(None);
                };
                if mir_value_type(&value) != *ty {
                    return Err(format!("internal: inconsistent MIR print_value in block {block}"));
                }
                let Some(mut steps) = steps_prefix(&own[..own.len() - 1], &spans[..spans.len() - 1]) else {
                    return Ok(None);
                };
                steps.push(MirStmt::PrintScalar { ty: *ty, value });
                return Ok(Some(MirStmt::Seq(steps)));
            }
            Ok(scalar_operand_value(operand, *ty).map(|value| MirStmt::PrintScalar { ty: *ty, value }))
        }
        // `let x = <value>` / `x = <value>`: the statement's last binding is
        // the destination local. A single-binding statement converts; a
        // statement that lowered sub-expression temporaries first keeps the
        // tree emitter.
        Statement::Declare(id, expr) | Statement::Assign(id, expr, _) => {
            let declare = matches!(stmt, Statement::Declare(..));
            let release_old = matches!(stmt, Statement::Assign(_, _, true));
            let Some((MirPlace::Local(target, ty), rvalue)) = own.last() else {
                if scalar_shaped_expr(expr) || matches!(expr, Expr::StrLit(..)) {
                    return Err(format!("internal: inconsistent MIR binding in block {block}"));
                }
                return Ok(None);
            };
            if target != id {
                return Err(format!("internal: inconsistent MIR binding in block {block}"));
            }
            if own.len() > 1 {
                if let Some(effect) = negate_reading(own, spans, *id, *ty, declare, block)? {
                    return Ok(Some(effect));
                }
                if let Some(effect) = len_reading(own, spans, *id, *ty, declare, block)? {
                    return Ok(Some(effect));
                }
                if let Some(effect) = bytes_reading(own, spans, *id, *ty, declare, release_old, block)? {
                    return Ok(Some(effect));
                }
                if let Some(effect) = slice_reading(own, spans, *id, *ty, declare, release_old, block)? {
                    return Ok(Some(effect));
                }
                return chain_effect(own, spans, *id, *ty, declare, release_old, block);
            }
            let place = MirPlace::Local(*target, *ty);
            if scalar_local_binding(&place, rvalue) {
                let Some(value) = scalar_local_value(*ty, rvalue) else {
                    return Err(format!("internal: inconsistent MIR scalar binding in block {block}"));
                };
                let effect = if declare {
                    MirStmt::Declare { id: *id, ty: *ty, value }
                } else {
                    MirStmt::Assign { id: *id, value }
                };
                return Ok(Some(effect));
            }
            if field_read_binding(&place, rvalue) {
                let MirRvalue::Use(MirOperand::Place(field_place)) = rvalue else {
                    unreachable!("field_read_binding admits only place reads");
                };
                let Some((root, base_ty, path, leaf_ty)) = field_place_chain(field_place) else {
                    return Ok(None);
                };
                if leaf_ty != *ty {
                    return Err(format!("internal: inconsistent MIR field read in block {block}"));
                }
                return Ok(Some(MirStmt::FieldRead {
                    id: *id,
                    declare,
                    ty: *ty,
                    root,
                    base_ty,
                    path,
                }));
            }
            if binary_binding(&place, rvalue) {
                let MirRvalue::Binary(lhs_op, op, rhs_op, result_ty, line, col) = rvalue else {
                    unreachable!("binary_binding admits only binary rvalues");
                };
                if result_ty != ty {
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
                return Ok(Some(MirStmt::Binary {
                    id: *id,
                    declare,
                    ty: *ty,
                    lhs,
                    op: op.clone(),
                    rhs,
                    line: *line,
                    col: *col,
                }));
            }
            if call_binding(&place, rvalue) {
                let (callee, call_args, ret_ty) = match rvalue {
                    MirRvalue::Call(fn_id, args, ret) => (CallCallee::Function(*fn_id), args, ret),
                    MirRvalue::FnCall(fn_id, args, ret) => (CallCallee::Closure(*fn_id), args, ret),
                    _ => unreachable!("call_binding admits only call rvalues"),
                };
                if ret_ty != ty {
                    return Err(format!("internal: inconsistent MIR call in block {block}"));
                }
                let mut args = Vec::with_capacity(call_args.len());
                for operand in call_args {
                    let Some(value) = call_arg(operand) else {
                        return Ok(None);
                    };
                    args.push(value);
                }
                return Ok(Some(MirStmt::Call {
                    id: *id,
                    declare,
                    ty: *ty,
                    callee,
                    args,
                }));
            }
            if *ty == Type::String
                && let MirRvalue::Binary(lhs_op, Kind::Plus, rhs_op, result_ty, line, col) = rvalue
                && *result_ty == Type::String
                && let Expr::Binary(lhs_expr, Kind::Plus, rhs_expr, _, _, _) = expr
                && let (Some(lhs), Some(rhs)) = (
                    str_concat_operand(lhs_expr, lhs_op),
                    str_concat_operand(rhs_expr, rhs_op),
                )
            {
                // Two literals materialise an `ae_string` temporary for the
                // right side in the tree emitter; keep that shape there.
                if matches!((&lhs, &rhs), (StrOperand::Lit(_), StrOperand::Lit(_))) {
                    return Ok(None);
                }
                return Ok(Some(MirStmt::StrConcat {
                    id: *id,
                    declare,
                    release_old,
                    lhs,
                    rhs,
                    line: *line,
                    col: *col,
                }));
            }
            if let MirRvalue::VecNew(elements, vec_ty, elem_ty, line, col) = rvalue {
                if vec_ty != ty || !(scalar_copy_type(*elem_ty) || *elem_ty == Type::String) {
                    return Ok(None);
                }
                let Some(elements) = elements
                    .iter()
                    .map(|element| vec_lit_item(element, *elem_ty))
                    .collect::<Option<Vec<_>>>()
                else {
                    return Ok(None);
                };
                return Ok(Some(MirStmt::VecLit {
                    id: *id,
                    declare,
                    release_old,
                    ty: *ty,
                    elem_ty: *elem_ty,
                    line: *line,
                    col: *col,
                    elements,
                }));
            }
            if let MirRvalue::Aggregate(sid, fields) = rvalue {
                if *ty != Type::Struct(*sid) {
                    return Err(format!("internal: inconsistent MIR struct literal in block {block}"));
                }
                let Some(fields) = aggregate_fields(fields) else {
                    return Ok(None);
                };
                return Ok(Some(MirStmt::StructLit {
                    id: *id,
                    declare,
                    release_old,
                    ty: *ty,
                    sid: *sid,
                    fields,
                }));
            }
            if let MirRvalue::AdtAggregate(_, eid, vidx, fields) = rvalue {
                if !matches!(*ty, Type::Enum(_, e) if e == *eid) {
                    return Err(format!("internal: inconsistent MIR enum literal in block {block}"));
                }
                let Some(fields) = aggregate_fields(fields) else {
                    return Ok(None);
                };
                return Ok(Some(MirStmt::EnumLit {
                    id: *id,
                    declare,
                    release_old,
                    ty: *ty,
                    eid: *eid,
                    vidx: *vidx,
                    fields,
                }));
            }
            if let Expr::StrLit(expected, line, col) = expr {
                let Some((text, tline, tcol)) = string_literal_value(*id, expected, *line, *col, &place, rvalue)
                else {
                    return Err(format!("internal: inconsistent MIR string binding in block {block}"));
                };
                let effect = if declare {
                    MirStmt::DeclareStr { id: *id, text, line: tline, col: tcol }
                } else {
                    MirStmt::AssignStr { id: *id, text, line: tline, col: tcol, release_old }
                };
                return Ok(Some(effect));
            }
            if scalar_shaped_expr(expr) || matches!(expr, Expr::StrLit(..)) {
                return Err(format!("internal: inconsistent MIR binding in block {block}"));
            }
            Ok(None)
        }
        // A field store emits from MIR when its value is a scalar literal,
        // scalar local or computed scalar temporary, or a string literal. Any
        // value temporaries form a chain before the store; owned moves and
        // aggregates keep the tree emitter.
        Statement::FieldStore(id, path, fty, _, base_ty, _) => {
            let Some((target, rvalue)) = own.last() else {
                return Err(format!("internal: inconsistent MIR field store in block {block}"));
            };
            if !field_target_matches(target, *id, path) {
                return Err(format!("internal: inconsistent MIR field store in block {block}"));
            }
            let mut steps = if own.len() > 1 {
                let Some(steps) = steps_prefix(&own[..own.len() - 1], &spans[..spans.len() - 1]) else {
                    return Ok(None);
                };
                steps
            } else {
                Vec::new()
            };
            let effect = match rvalue {
                MirRvalue::Use(MirOperand::Str(text, line, col)) if *fty == Type::String => MirStmt::FieldStoreStr {
                    id: *id,
                    path: path.clone(),
                    base_ty: *base_ty,
                    text: Rc::clone(text),
                    line: *line,
                    col: *col,
                },
                MirRvalue::Use(operand) if scalar_copy_type(*fty) => {
                    let Some(value) = operand_scalar_value(operand) else {
                        return Ok(None);
                    };
                    if mir_value_type(&value) != *fty {
                        return Err(format!("internal: inconsistent MIR field store in block {block}"));
                    }
                    MirStmt::FieldStoreScalar {
                        id: *id,
                        path: path.clone(),
                        base_ty: *base_ty,
                        fty: *fty,
                        value,
                    }
                }
                other if scalar_copy_type(*fty) => {
                    let span = spans.last().copied().unwrap_or_default();
                    let Some(expr) = temp_step(*fty, other, span) else {
                        return Ok(None);
                    };
                    MirStmt::FieldStoreExpr {
                        id: *id,
                        path: path.clone(),
                        base_ty: *base_ty,
                        fty: *fty,
                        expr,
                    }
                }
                _ => return Ok(None),
            };
            if steps.is_empty() {
                return Ok(Some(effect));
            }
            steps.push(effect);
            Ok(Some(MirStmt::Seq(steps)))
        }
        // `BindPayload` lowers to exactly one `bind_payload` binding: the
        // destination slot, the match subject, then (variant, index) pairs.
        Statement::BindPayload(bid, subject, path, ty) => {
            let mismatch = || format!("internal: inconsistent MIR bind_payload in block {block}");
            let [(_, MirRvalue::Intrinsic("bind_payload", args, _))] = own else {
                return Err(mismatch());
            };
            if args.len() != 2 + 2 * path.len() {
                return Err(mismatch());
            }
            let matches_slot = matches!(
                &args[0],
                MirOperand::Place(MirPlace::Local(id, place_ty)) if id == bid && place_ty == ty
            );
            let matches_subject = matches!(&args[1], MirOperand::Int(v) if *v == *subject as i64);
            if !matches_slot || !matches_subject {
                return Err(mismatch());
            }
            for (step, (variant, index)) in path.iter().enumerate() {
                let pair = (&args[2 + step * 2], &args[3 + step * 2]);
                let ok = matches!(pair.0, MirOperand::Int(v) if *v == *variant as i64)
                    && matches!(pair.1, MirOperand::Int(v) if *v == *index as i64);
                if !ok {
                    return Err(mismatch());
                }
            }
            Ok(Some(MirStmt::BindPayload { id: *bid, subject: *subject, path: path.clone(), ty: *ty }))
        }
        // A string-literal push on a string vector emits from the MIR `push`
        // binding; view, owned-string, complex and non-scalar pushes keep the
        // tree emitter.
        Statement::StrVecPush(id, value, line, col, borrowed) => {
            let mismatch = || format!("internal: inconsistent MIR push in block {block}");
            let Some((_, MirRvalue::Intrinsic("push", args, _))) = own.last() else {
                return Err(mismatch());
            };
            let [MirOperand::Place(MirPlace::Local(vid, _)), operand] = args.as_slice() else {
                return Err(mismatch());
            };
            if vid != id {
                return Err(mismatch());
            }
            if own.len() > 1 {
                return Ok(None);
            }
            match (value, operand, borrowed) {
                // A string literal push copies the literal into an owned element.
                (Expr::StrLit(expected, text_line, text_col), MirOperand::Str(text, tline, tcol), false) => {
                    if text.as_ref() != expected.as_str() || tline != text_line || tcol != text_col {
                        return Ok(None);
                    }
                    Ok(Some(MirStmt::PushStr {
                        id: *id,
                        text: Rc::clone(text),
                        text_line: *tline,
                        text_col: *tcol,
                        line: *line,
                        col: *col,
                    }))
                }
                // `push(sv, s)` moves an owned string local into the vector:
                // probe the source occurrence, push its snapshot, forfeit it.
                (
                    Expr::Variable(src, Type::String, ..),
                    MirOperand::Place(MirPlace::Local(slot, Type::String)),
                    false,
                ) if src == slot => {
                    let span = spans.last().copied().unwrap_or_default();
                    if span.base_line == 0 {
                        return Ok(None);
                    }
                    Ok(Some(MirStmt::PushStrMove {
                        id: *id,
                        src: *src,
                        probe_line: span.base_line,
                        probe_col: span.base_col,
                        line: *line,
                        col: *col,
                    }))
                }
                _ => Ok(None),
            }
        }
        Statement::GVecPush(id, _, elem_ty, line, col) => {
            let mismatch = || format!("internal: inconsistent MIR push in block {block}");
            let Some((_, MirRvalue::Intrinsic("push", args, _))) = own.last() else {
                return Err(mismatch());
            };
            let [MirOperand::Place(MirPlace::Local(vid, _)), value] = args.as_slice() else {
                return Err(mismatch());
            };
            if vid != id {
                return Err(mismatch());
            }
            let mut steps = if own.len() > 1 {
                let Some(steps) = steps_prefix(&own[..own.len() - 1], &spans[..spans.len() - 1]) else {
                    return Ok(None);
                };
                steps
            } else {
                Vec::new()
            };
            if !scalar_copy_type(*elem_ty) {
                return Ok(None);
            }
            let Some(value) = operand_scalar_value(value) else {
                return Ok(None);
            };
            if mir_value_type(&value) != *elem_ty {
                return Err(mismatch());
            }
            steps.push(MirStmt::PushScalar { id: *id, elem_ty: *elem_ty, value, line: *line, col: *col });
            if steps.len() == 1 {
                return Ok(Some(steps.pop().expect("one step")));
            }
            Ok(Some(MirStmt::Seq(steps)))
        }
        Statement::StrVecPop(id, line, col) => {
            let mismatch = || format!("internal: inconsistent MIR pop in block {block}");
            let [(_, MirRvalue::Intrinsic("pop", args, _))] = own else {
                return Err(mismatch());
            };
            let [MirOperand::Place(MirPlace::Local(vid, _))] = args.as_slice() else {
                return Err(mismatch());
            };
            if vid != id {
                return Err(mismatch());
            }
            Ok(Some(MirStmt::VecPop { id: *id, elem_ty: Type::String, line: *line, col: *col }))
        }
        Statement::GVecPop(id, elem_ty, line, col) => {
            let mismatch = || format!("internal: inconsistent MIR pop in block {block}");
            let [(_, MirRvalue::Intrinsic("pop", args, _))] = own else {
                return Err(mismatch());
            };
            let [MirOperand::Place(MirPlace::Local(vid, _))] = args.as_slice() else {
                return Err(mismatch());
            };
            if vid != id {
                return Err(mismatch());
            }
            Ok(Some(MirStmt::VecPop { id: *id, elem_ty: *elem_ty, line: *line, col: *col }))
        }
        // A bool `assert` over a folded literal or bool local emits from MIR;
        // an unfolded condition lowers a temporary chain first, whose computed
        // bool the assertion tests.
        Statement::Assert(condition, line, col) => {
            let mismatch = || format!("internal: inconsistent MIR assert in block {block}");
            let Some((_, MirRvalue::Intrinsic("assert", args, _))) = own.last() else {
                return Err(mismatch());
            };
            let [operand] = args.as_slice() else {
                return Err(mismatch());
            };
            if own.len() > 1 {
                let Some(mut steps) = steps_prefix(&own[..own.len() - 1], &spans[..spans.len() - 1]) else {
                    return Ok(None);
                };
                let value = match operand {
                    MirOperand::Place(MirPlace::Temp(id, Type::Bool)) => AssertCond::Temp(*id),
                    MirOperand::Bool(v) => AssertCond::Bool(*v),
                    MirOperand::Place(MirPlace::Local(id, Type::Bool)) => AssertCond::Local(*id),
                    _ => return Ok(None),
                };
                steps.push(MirStmt::Assert { value, line: *line, col: *col });
                return Ok(Some(MirStmt::Seq(steps)));
            }
            let value = match (condition, [operand].as_slice()) {
                (Expr::BoolLit(b), [MirOperand::Bool(v)]) if b == v => AssertCond::Bool(*v),
                (Expr::Variable(id, Type::Bool, ..), [MirOperand::Place(MirPlace::Local(v, Type::Bool))])
                    if id == v => AssertCond::Local(*v),
                (_, [MirOperand::Bool(v)]) => AssertCond::Bool(*v),
                (_, [MirOperand::Place(MirPlace::Local(v, Type::Bool))]) => AssertCond::Local(*v),
                _ => return Ok(None),
            };
            Ok(Some(MirStmt::Assert { value, line: *line, col: *col }))
        }
        Statement::Frees(expected) => {
            let mismatch = || format!("internal: inconsistent MIR releases in block {block}");
            let [(_, MirRvalue::Intrinsic("releases", operands, _))] = own else {
                return Err(mismatch());
            };
            let mut slots = Vec::with_capacity(operands.len());
            for operand in operands {
                let MirOperand::Place(MirPlace::Local(id, ty)) = operand else {
                    return Err(mismatch());
                };
                slots.push((*id, *ty));
            }
            if &slots != expected {
                return Err(mismatch());
            }
            Ok(Some(MirStmt::Releases(slots)))
        }
        Statement::ResetTokens(source, dest) => {
            let mismatch = || format!("internal: inconsistent MIR reset_tokens in block {block}");
            let [(_, MirRvalue::Intrinsic("reset_tokens", operands, _))] = own else {
                return Err(mismatch());
            };
            // Lowering puts the destination first.
            use MirOperand::Place;
            use MirPlace::Local;
            let [Place(Local(iteration, Type::Tokens)), Place(Local(cursor, Type::Tokens))]
                = operands.as_slice() else {
                return Err(mismatch());
            };
            if (cursor, iteration) != (source, dest) {
                return Err(mismatch());
            }
            Ok(Some(MirStmt::ResetTokens { cursor: *cursor, iteration: *iteration }))
        }
        // The outer source is used by move analysis only.
        Statement::AdvanceTokens(_, source, elem, flag) => {
            let mismatch = || format!("internal: inconsistent MIR advance_tokens in block {block}");
            let [(_, MirRvalue::Intrinsic("advance_tokens", operands, _))] = own else {
                return Err(mismatch());
            };
            use MirOperand::Place;
            use MirPlace::Local;
            let [
                Place(Local(cursor, Type::Tokens)),
                Place(Local(element, Type::StrView)),
                Place(Local(advanced, Type::Bool)),
            ] = operands.as_slice() else {
                return Err(mismatch());
            };
            if (cursor, element, advanced) != (source, elem, flag) {
                return Err(mismatch());
            }
            Ok(Some(MirStmt::AdvanceTokens {
                cursor: *cursor,
                element: *element,
                advanced: *advanced,
            }))
        }
        _ => Ok(None),
    }
}

impl BlockEmission {
    pub(in crate::frontend) fn prepare(block: &mut MirBlock) -> Result<Self, String> {
        // Group bindings by the statement that lowered them. The owner index
        // is maintained by lowering, linear-block fusion and drop elaboration,
        // so each statement sees exactly its own bindings and nothing else's.
        let mut owned: Vec<Vec<(&MirPlace, &MirRvalue)>> = vec![Vec::new(); block.statements.len()];
        let mut spans: Vec<Vec<SourceSpan>> = vec![Vec::new(); block.statements.len()];
        for binding in &block.bindings {
            if binding.owner >= owned.len() {
                return Err(format!("internal: orphan MIR binding in block {}", block.id));
            }
            owned[binding.owner].push((&binding.target, &binding.rvalue));
            spans[binding.owner].push(binding.span);
        }
        let mut plan = Self::default();
        let mut offset = 0;
        let mut removed = vec![false; block.statements.len()];
        for (index, stmt) in block.statements.iter().enumerate() {
            match extract_effect(stmt, &owned[index], &spans[index], block.id)? {
                Some(effect) => {
                    removed[index] = true;
                    plan.effects.push((offset, effect));
                }
                None => {
                    report_fallback(stmt);
                    offset += 1;
                }
            }
        }
        // Only a final cleanup can move past evaluation of the terminator.
        if matches!(block.terminator, CfgTerminator::Return(_) | CfgTerminator::Exit(_))
            && matches!(plan.effects.last(), Some((end, MirStmt::Releases(_))) if *end == offset)
        {
            if let Some((_, MirStmt::Releases(slots))) = plan.effects.pop() {
                plan.deferred = slots;
            }
        }
        let mut index = 0;
        block.statements.retain(|_| {
            let keep = !removed[index];
            index += 1;
            keep
        });
        Ok(plan)
    }
}
