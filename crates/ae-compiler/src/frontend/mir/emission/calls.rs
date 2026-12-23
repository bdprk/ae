//! Statement-level call helpers.
use super::*;
use super::values::{call_arg, call_arg_with_ast};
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
    block: usize,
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
