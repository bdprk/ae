//! Multi-function MIR module evaluator with step-budget and call-depth guards.

use std::collections::HashMap;

use ae_ty::DefId;

use crate::ir::{BasicBlockId, Body};
use crate::validate::validate;

use super::{DEFAULT_CALL_DEPTH_LIMIT, DEFAULT_STEP_LIMIT, MirEvalError, MirValue, eval_frame};

struct ModuleIndex<'a> {
    by_name: HashMap<&'a str, &'a Body>,
    by_def: HashMap<DefId, &'a Body>,
}

impl<'a> ModuleIndex<'a> {
    fn build(bodies: &'a [Body]) -> Result<Self, MirEvalError> {
        let mut by_name = HashMap::with_capacity(bodies.len());
        let mut by_def = HashMap::with_capacity(bodies.len());
        for body in bodies {
            if let Err(errs) = validate(body) {
                return Err(MirEvalError::InvalidBody(errs));
            }
            by_name.insert(body.name.as_str(), body);
            if let Some(def) = body.def {
                by_def.insert(def, body);
            }
        }
        Ok(Self { by_name, by_def })
    }

    fn resolve_callee(
        &self,
        caller: &Body,
        block: BasicBlockId,
        func: MirValue,
    ) -> Result<&'a Body, MirEvalError> {
        match func {
            MirValue::FnDef(def_id) => {
                if let Some(&callee) = self.by_def.get(&def_id) {
                    return Ok(callee);
                }
                if let Some(name) = caller
                    .intrinsics
                    .get(&def_id)
                    .or_else(|| caller.externs.get(&def_id))
                {
                    if let Some(&callee) = self.by_name.get(name.as_str()) {
                        return Ok(callee);
                    }
                    return Err(MirEvalError::UnknownFunction {
                        block,
                        name: name.clone(),
                    });
                }
                Err(MirEvalError::UnknownFunction {
                    block,
                    name: format!("fn#{}", def_id.0),
                })
            }
            MirValue::String(name) => self
                .by_name
                .get(name.as_str())
                .copied()
                .ok_or(MirEvalError::UnknownFunction { block, name }),
            other => Err(MirEvalError::TypeMismatch {
                block,
                detail: format!("Call target must be FnDef or String, found {other:?}"),
            }),
        }
    }
}

/// Evaluates `entry` in `bodies` with `args` using [`DEFAULT_STEP_LIMIT`] and
/// [`DEFAULT_CALL_DEPTH_LIMIT`].
pub fn eval_module(
    bodies: &[Body],
    entry: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    eval_module_with_limit(
        bodies,
        entry,
        args,
        DEFAULT_STEP_LIMIT,
        DEFAULT_CALL_DEPTH_LIMIT,
    )
}

/// Evaluates `entry` in `bodies` with `args`, enforcing `max_steps` and `max_call_depth`.
pub fn eval_module_with_limit(
    bodies: &[Body],
    entry: &str,
    args: &[MirValue],
    max_steps: usize,
    max_call_depth: usize,
) -> Result<MirValue, MirEvalError> {
    let index = ModuleIndex::build(bodies)?;
    let entry_body =
        index
            .by_name
            .get(entry)
            .copied()
            .ok_or_else(|| MirEvalError::UnknownFunction {
                block: BasicBlockId::ENTRY,
                name: entry.to_string(),
            })?;

    let mut steps = 0usize;
    eval_in_module(
        &index,
        entry_body,
        args,
        &mut steps,
        max_steps,
        0,
        max_call_depth,
    )
}

fn eval_in_module(
    index: &ModuleIndex<'_>,
    body: &Body,
    args: &[MirValue],
    steps: &mut usize,
    max_steps: usize,
    depth: usize,
    max_call_depth: usize,
) -> Result<MirValue, MirEvalError> {
    eval_frame(
        body,
        args,
        steps,
        max_steps,
        &mut |block, func, call_args, steps| {
            let next_depth = depth + 1;
            if next_depth > max_call_depth {
                return Err(MirEvalError::CallDepthExceeded {
                    limit: max_call_depth,
                });
            }
            let callee = index.resolve_callee(body, block, func)?;
            eval_in_module(
                index,
                callee,
                &call_args,
                steps,
                max_steps,
                next_depth,
                max_call_depth,
            )
        },
    )
}
