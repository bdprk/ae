//! String-operand helpers for the chain emitter: call view-release tracking and
//! the two-operand string builtin (`find`/`split`/`contains`/...) reader.
use super::*;
use super::super::{Kind, MirOperand, MirPlace, MirRvalue, SourceSpan};
use super::chains::{steps_prefix, RESERVED_CONCAT_LHS, RESERVED_CONCAT_RESULT};
use super::values::str_concat_operand;
use super::values::field_place_chain;
use super::values::{operand_scalar_type, operand_scalar_value};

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
        // A view of a string literal materialises its own buffer inside the
        // view step; the release target is the view temporary itself.
        if matches!(view_args.as_slice(), [MirOperand::Str(..)]) {
            releases.push(*view_id);
            continue;
        }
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

// Classify one concatenation operand with the AST available: the AST supplies
// the probe position of an owned string local (which MIR alone does not carry),
// while a computed temporary falls back to the MIR-only classifier.
fn concat_operand_ast(
    ast: Option<&crate::frontend::Expr>,
    operand: &MirOperand,
    own: &[(&MirPlace, &MirRvalue)],
) -> Option<StrOperand> {
    if let Some(ast) = ast
        && let Some(op) = str_concat_operand(ast, operand)
    {
        return Some(op);
    }
    chain_str_operand(own, operand)
}

// `let x = a + b` / `x = a + b` where `a`/`b` may include an owned string local
// (whose probe position only the AST knows) and a computed temporary produced by
// an earlier step. Emits the same `StrConcat` effect as the single-binding path.
pub(super) fn concat_reading(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    release_old: bool,
    _block: usize,
    expr: &crate::frontend::Expr,
) -> Result<Option<MirStmt>, String> {
    if ty != Type::String {
        return Ok(None);
    }
    let Some((MirPlace::Local(dest, dest_ty), last)) = own.last() else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty {
        return Ok(None);
    }
    let MirRvalue::Binary(lhs_op, Kind::Plus, rhs_op, result_ty, line, col) = last else {
        return Ok(None);
    };
    if *result_ty != Type::String {
        return Ok(None);
    }
    let crate::frontend::Expr::Binary(lhs_expr, Kind::Plus, rhs_expr, _, _, _) = expr else {
        return Ok(None);
    };
    let Some(mut steps) = steps_prefix(&own[..own.len() - 1], &spans[..spans.len() - 1]) else {
        return Ok(None);
    };
    // `"k" + to_string(i)` never materialises the `to_string` temporary: the
    // tree emitter formats the integer into a stack buffer named after the
    // concatenation result.
    if let Some((lit, lit_left, value, from, skip)) = digits_concat(own, lhs_op, rhs_op) {
        drop_skipped_steps(&mut steps, &skip);
        steps.push(MirStmt::StrCatLitBuf {
            id,
            declare,
            release_old,
            lit,
            lit_left,
            value,
            from,
            line: *line,
            col: *col,
        });
        return Ok(Some(MirStmt::Seq(steps)));
    }
    let (Some(lhs), Some(rhs)) = (
        concat_operand_ast(Some(lhs_expr), lhs_op, own),
        concat_operand_ast(Some(rhs_expr), rhs_op, own),
    ) else {
        return Ok(None);
    };
    if matches!((&lhs, &rhs), (StrOperand::Lit(_), StrOperand::Lit(_))) {
        return Ok(None);
    }
    // The tree emitter evaluates operands left-to-right. Lowering pre-computes
    // a computed right-hand side into earlier steps, so `owned_local +
    // computed` snapshots the local first, then runs those steps, then
    // concatenates the snapshot with the computed temporary.
    if let StrOperand::Owned { id: src, probe_line, probe_col } = &lhs
        && (!steps.is_empty() || matches!(&rhs, StrOperand::TempOwned(_)))
    {
        let mut seq = vec![
            MirStmt::ReserveTemp { temp: RESERVED_CONCAT_RESULT },
            MirStmt::SnapshotOwnedStr {
                temp: RESERVED_CONCAT_LHS,
                src: *src,
                probe_line: *probe_line,
                probe_col: *probe_col,
            },
        ];
        seq.extend(steps);
        seq.push(MirStmt::StrConcat {
            id,
            declare,
            release_old,
            lhs: StrOperand::TempOwned(RESERVED_CONCAT_LHS),
            rhs,
            result_id: Some(RESERVED_CONCAT_RESULT),
            forfeit: Some(*src),
            line: *line,
            col: *col,
        });
        return Ok(Some(MirStmt::Seq(seq)));
    }
    let owned = matches!(lhs, StrOperand::TempOwned(_)) || matches!(rhs, StrOperand::TempOwned(_));
    let result_id = if owned {
        steps.insert(0, MirStmt::ReserveTemp { temp: RESERVED_CONCAT_RESULT });
        Some(RESERVED_CONCAT_RESULT)
    } else {
        None
    };
    steps.push(MirStmt::StrConcat {
        id,
        declare,
        release_old,
        lhs,
        rhs,
        result_id,
        forfeit: None,
        line: *line,
        col: *col,
    });
    Ok(Some(MirStmt::Seq(steps)))
}


// A concatenation operand from MIR alone: a literal, a borrowed view local, a
// string field place, or the alias of a field-view step. An owned string local
// needs the AST variable position for its moved probe, so that shape keeps the
// tree emitter.
pub(super) fn chain_str_operand(own: &[(&MirPlace, &MirRvalue)], operand: &MirOperand) -> Option<StrOperand> {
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
            // Follow `t = u` String copy aliases the lowering inserts: the C
            // temporary name is shared, so classification keys on the ultimate
            // defining rvalue.
            let mut cur = *id;
            let defining = loop {
                let rvalue = own.iter().find_map(|(target, rvalue)| {
                    matches!(target, MirPlace::Temp(alias, Type::String) if *alias == cur).then_some(*rvalue)
                })?;
                match rvalue {
                    MirRvalue::Use(MirOperand::Place(MirPlace::Temp(inner, Type::String))) => cur = *inner,
                    other => break other,
                }
            };
            match defining {
                // A field-view alias writes no C statement; the concatenation
                // copies the member lvalue in place.
                MirRvalue::Use(MirOperand::Place(MirPlace::Field(..))) => {
                    Some(StrOperand::TempView(cur))
                }
                // An owned temporary (a call result or a slice) is consumed by
                // `ae_str_cat` as-is; its C number is reserved ahead of it.
                MirRvalue::Call(..) | MirRvalue::FnCall(..) => Some(StrOperand::TempOwned(cur)),
                MirRvalue::Intrinsic("slice" | "to_string" | "float_to_string" | "trim", ..) => {
                    Some(StrOperand::TempOwned(cur))
                }
                // A string-vector element is a borrow: the concatenation copies
                // the `AE_VIEW((*ae_strvec_get(...)))` alias.
                MirRvalue::Intrinsic("index", ..) => Some(StrOperand::TempView(cur)),
                MirRvalue::Binary(_, Kind::Plus, _, Type::String, _, _) => Some(StrOperand::TempOwned(cur)),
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

// Drop chain steps whose temporaries a fused `"k" + to_string(i)` consumes
// without materialising (`to_string` itself and the copy aliases lowering
// inserts after it).
pub(super) fn drop_skipped_steps(steps: &mut Vec<MirStmt>, skip: &[usize]) {
    steps.retain(|step| !matches!(step, MirStmt::Step { temp, .. } if skip.contains(temp)));
}

// Rewrite nested `"k" + to_string(i)` steps into the tree emitter's stack
// buffer form and drop the `to_string` temporaries those steps no longer use.
pub(super) fn fuse_digit_concat_steps(own: &[(&MirPlace, &MirRvalue)], steps: &mut Vec<MirStmt>) {
    let mut skip = Vec::new();
    for (target, rvalue) in own {
        let MirPlace::Temp(temp, Type::String) = target else { continue };
        let MirRvalue::Binary(lhs_op, Kind::Plus, rhs_op, Type::String, line, col) = rvalue else { continue };
        let Some((lit, lit_left, value, from, fused_skip)) = digits_concat(own, lhs_op, rhs_op) else { continue };
        if let Some(MirStmt::Step { expr, .. }) = steps.iter_mut().find(|step| {
            matches!(step, MirStmt::Step { temp: step_temp, .. } if step_temp == temp)
        }) {
            *expr = TempExpr::StrCatLitBuf { lit, lit_left, value, from, line: *line, col: *col };
            skip.extend(fused_skip);
        }
    }
    drop_skipped_steps(steps, &skip);
}

// `"literal" + to_string(int)` / `to_string(int) + "literal"`: the integer
// operand, its type, and the temporaries the fused form does not emit.
fn digits_concat(
    own: &[(&MirPlace, &MirRvalue)],
    lhs: &MirOperand,
    rhs: &MirOperand,
) -> Option<(Rc<str>, bool, MirValue, Type, Vec<usize>)> {
    match (lhs, rhs) {
        (MirOperand::Str(text, _, _), other) => {
            let (value, from, skip) = tostring_int_digits(own, other)?;
            Some((Rc::clone(text), true, value, from, skip))
        }
        (other, MirOperand::Str(text, _, _)) => {
            let (value, from, skip) = tostring_int_digits(own, other)?;
            Some((Rc::clone(text), false, value, from, skip))
        }
        _ => None,
    }
}

fn tostring_int_digits(
    own: &[(&MirPlace, &MirRvalue)],
    operand: &MirOperand,
) -> Option<(MirValue, Type, Vec<usize>)> {
    let MirOperand::Place(MirPlace::Temp(id, Type::String)) = operand else {
        return None;
    };
    let mut skip = Vec::new();
    let mut cur = *id;
    loop {
        skip.push(cur);
        let rvalue = own.iter().find_map(|(target, rvalue)| {
            matches!(target, MirPlace::Temp(alias, Type::String) if *alias == cur).then_some(*rvalue)
        })?;
        match rvalue {
            MirRvalue::Use(MirOperand::Place(MirPlace::Temp(inner, Type::String))) => cur = *inner,
            MirRvalue::Intrinsic("to_string", args, Type::String) => {
                let [arg] = args.as_slice() else { return None };
                let from = operand_scalar_type(arg)?;
                if !matches!(from, Type::Int(_)) {
                    return None;
                }
                let value = operand_scalar_value(arg)?;
                return Some((value, from, skip));
            }
            _ => return None,
        }
    }
}
