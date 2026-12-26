//! Pure MIR reference evaluator / interpreter (P3.1/P3.2).
//!
//! Executes a validated MIR [`Body`] in isolation with explicit dynamic tracking
//! of per-local initialization and moved state, checked integer arithmetic,
//! assertion checks, and a configurable step-limit guard.

mod drop;
mod host;
mod module;
mod ops;
mod place;
mod send;
mod step;
mod value;

pub use host::{BuiltinHost, HostAdapter, HostCall, RejectHost};
pub use module::{
    eval_module, eval_module_with_host, eval_module_with_limit,
};
pub use value::{
    DEFAULT_CALL_DEPTH_LIMIT, DEFAULT_STEP_LIMIT, MapKey, MirEvalError, MirValue, TokenCursor,
};

use crate::ir::{BasicBlockId, Body, LocalId, Place, TerminatorKind};
use crate::validate::validate;

use ops::eval_operand;
use place::{drop_place, read_place, write_place};
use step::{exec_statement, format_assert_message, value_to_switch_key};

#[derive(Clone, Debug)]
pub(super) enum LocalSlot {
    Uninit,
    Moved,
    Init(MirValue),
}

/// Evaluates `body` with `args` using [`DEFAULT_STEP_LIMIT`].
pub fn eval_body(body: &Body, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    eval_body_with_limit(body, args, DEFAULT_STEP_LIMIT)
}

/// Evaluates `body` with `args` and a custom execution `step_limit`.
pub fn eval_body_with_limit(
    body: &Body,
    args: &[MirValue],
    step_limit: usize,
) -> Result<MirValue, MirEvalError> {
    if let Err(errs) = validate(body) {
        return Err(MirEvalError::InvalidBody(errs));
    }

    let mut steps = 0usize;
    struct SingleBodyHooks;
    impl FrameHooks for SingleBodyHooks {
        fn call(
            &mut self,
            block: BasicBlockId,
            _func: MirValue,
            _args: Vec<MirValue>,
            _destination: &Place,
            _steps: &mut usize,
        ) -> Result<MirValue, MirEvalError> {
            Err(MirEvalError::UnsupportedFeature {
                block,
                detail: "TerminatorKind::Call is not supported in single-body pure MIR eval"
                    .to_string(),
            })
        }

        fn drop(
            &mut self,
            block: BasicBlockId,
            place: &Place,
            slots: &mut [LocalSlot],
            _steps: &mut usize,
        ) -> Result<(), MirEvalError> {
            drop_place(block, place, slots)
        }
    }
    eval_frame(body, args, &mut steps, step_limit, &mut SingleBodyHooks)
}

/// Executes a validated `body` frame, delegating `TerminatorKind::Call` to `on_call`.
pub(super) trait FrameHooks {
    fn call(
        &mut self,
        block: BasicBlockId,
        func: MirValue,
        args: Vec<MirValue>,
        destination: &Place,
        steps: &mut usize,
    ) -> Result<MirValue, MirEvalError>;

    fn drop(
        &mut self,
        block: BasicBlockId,
        place: &Place,
        slots: &mut [LocalSlot],
        steps: &mut usize,
    ) -> Result<(), MirEvalError>;
}

pub(super) fn eval_frame(
    body: &Body,
    args: &[MirValue],
    steps: &mut usize,
    step_limit: usize,
    hooks: &mut dyn FrameHooks,
) -> Result<MirValue, MirEvalError> {
    if args.len() != body.arg_count {
        return Err(MirEvalError::ArgCountMismatch {
            expected: body.arg_count,
            found: args.len(),
        });
    }

    let mut slots = vec![LocalSlot::Uninit; body.locals.len()];
    for (i, arg) in args.iter().enumerate() {
        slots[i + 1] = LocalSlot::Init(arg.clone());
    }

    let mut current_bb = BasicBlockId::ENTRY;

    loop {
        let bb = &body.basic_blocks[current_bb.index()];

        for stmt in &bb.statements {
            *steps += 1;
            if *steps > step_limit {
                return Err(MirEvalError::StepLimitExceeded { limit: step_limit });
            }
            if let crate::ir::StatementKind::Drop(place) = &stmt.kind {
                hooks.drop(current_bb, place, &mut slots, steps)?;
            } else {
                exec_statement(current_bb, &stmt.kind, &mut slots)?;
            }
        }

        *steps += 1;
        if *steps > step_limit {
            return Err(MirEvalError::StepLimitExceeded { limit: step_limit });
        }

        let term = bb
            .terminator
            .as_ref()
            .expect("validated body always has terminator");

        match &term.kind {
            TerminatorKind::Goto { target } => {
                current_bb = *target;
            }
            TerminatorKind::SwitchInt { discr, targets } => {
                let val = eval_operand(current_bb, discr, &mut slots)?;
                let key = value_to_switch_key(current_bb, &val)?;
                current_bb = targets
                    .cases
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, t)| *t)
                    .unwrap_or(targets.otherwise);
            }
            TerminatorKind::Assert {
                cond,
                expected,
                msg,
                target,
            } => {
                let val = eval_operand(current_bb, cond, &mut slots)?;
                let MirValue::Bool(actual) = val else {
                    return Err(MirEvalError::TypeMismatch {
                        block: current_bb,
                        detail: format!("Assert condition must be Bool, found {val:?}"),
                    });
                };
                if actual != *expected {
                    let message = format_assert_message(msg);
                    return Err(MirEvalError::AssertionFailed {
                        block: current_bb,
                        message,
                    });
                }
                current_bb = *target;
            }
            TerminatorKind::Drop { place, target, .. } => {
                hooks.drop(current_bb, place, &mut slots, steps)?;
                current_bb = *target;
            }
            TerminatorKind::Return => {
                let ret = read_place(current_bb, &Place::from_local(LocalId::RETURN_PLACE), &slots)?;
                for index in (1..slots.len()).rev() {
                    let ty = body.locals.get(index).map(|decl| decl.ty);
                    let peeled_container = matches!(
                        &slots[index],
                        LocalSlot::Init(value)
                            if matches!(value.peel(), MirValue::Vector(_) | MirValue::Map(_))
                    );
                    let reclaim = peeled_container
                        || matches!(
                            ty,
                            Some(
                                ae_ty::TyKind::Vector(_)
                                    | ae_ty::TyKind::VectorRef(_)
                                    | ae_ty::TyKind::MapOf(_)
                                    | ae_ty::TyKind::MapRef(_)
                                    | ae_ty::TyKind::TaskScope
                                    | ae_ty::TyKind::Guard
                                    | ae_ty::TyKind::Thread(_)
                            )
                        );
                    if reclaim && matches!(slots[index], LocalSlot::Init(MirValue::Alias(_))) {
                        slots[index] = LocalSlot::Uninit;
                    } else if reclaim && matches!(slots[index], LocalSlot::Init(_)) {
                        hooks.drop(
                            current_bb,
                            &Place::from_local(LocalId(index as u32)),
                            &mut slots,
                            steps,
                        )?;
                    }
                }
                return Ok(ret);
            }
            TerminatorKind::Unreachable => {
                return Err(MirEvalError::UnreachableExecuted { block: current_bb });
            }
            TerminatorKind::Call {
                func,
                args,
                destination,
                target,
            } => {
                let func_val = eval_operand(current_bb, func, &mut slots)?;
                let mut arg_vals = Vec::with_capacity(args.len());
                for arg in args {
                    arg_vals.push(eval_operand(current_bb, arg, &mut slots)?);
                }
                let ret_val = hooks.call(current_bb, func_val, arg_vals, destination, steps)?;
                write_place(current_bb, destination, ret_val, &mut slots)?;
                match target {
                    Some(next_bb) => current_bb = *next_bb,
                    None => return Err(MirEvalError::UnreachableExecuted { block: current_bb }),
                }
            }
        }
    }
}
