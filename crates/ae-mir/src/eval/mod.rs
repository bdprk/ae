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

mod frame;
pub(super) use frame::eval_frame;
