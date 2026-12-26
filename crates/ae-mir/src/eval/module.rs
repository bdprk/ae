//! Multi-function MIR module evaluator with step-budget and call-depth guards.

use std::collections::HashMap;

use ae_ty::DefId;

use crate::ir::{BasicBlockId, Body, Place};
use crate::validate::validate;

use super::host::{HostAdapter, HostCall, RejectHost};
use super::{
    DEFAULT_CALL_DEPTH_LIMIT, DEFAULT_STEP_LIMIT, FrameHooks, LocalSlot, MirEvalError, MirValue,
    eval_frame,
};

pub(super) struct ModuleIndex<'a> {
    pub(super) bodies: &'a [Body],
    by_name: HashMap<&'a str, &'a Body>,
    by_def: HashMap<DefId, &'a Body>,
}

enum ThreadSlot {
    Done(MirValue),
    Join(std::thread::JoinHandle<Result<super::send::SendValue, String>>),
}

enum Callee<'a> {
    Body(&'a Body),
    Host(String),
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
        Ok(Self {
            bodies,
            by_name,
            by_def,
        })
    }

    pub(super) fn body_of(&self, def: DefId) -> Option<&'a Body> {
        self.by_def.get(&def).copied()
    }

    fn resolve_callee(
        &self,
        caller: &Body,
        block: BasicBlockId,
        func: MirValue,
    ) -> Result<Callee<'a>, MirEvalError> {
        match func.peel() {
            MirValue::FnDef(def_id) => {
                if let Some(&callee) = self.by_def.get(&def_id) {
                    return Ok(Callee::Body(callee));
                }
                if let Some(name) = caller
                    .meta.intrinsics
                    .get(&def_id)
                    .or_else(|| caller.meta.externs.get(&def_id))
                {
                    if let Some(&callee) = self.by_name.get(name.as_str()) {
                        return Ok(Callee::Body(callee));
                    }
                    return Ok(Callee::Host(name.clone()));
                }
                Err(MirEvalError::UnknownFunction {
                    block,
                    name: format!("fn#{}", def_id.0),
                })
            }
            MirValue::String(name) => {
                if let Some(&callee) = self.by_name.get(name.as_str()) {
                    Ok(Callee::Body(callee))
                } else {
                    Ok(Callee::Host(name))
                }
            }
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
    let mut host = RejectHost;
    eval_module_with_host(
        bodies,
        entry,
        args,
        max_steps,
        max_call_depth,
        &mut host,
    )
}

/// Evaluates `entry` with an explicit [`HostAdapter`] for intrinsic and extern calls.
pub fn eval_module_with_host(
    bodies: &[Body],
    entry: &str,
    args: &[MirValue],
    max_steps: usize,
    max_call_depth: usize,
    host: &mut dyn HostAdapter,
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
    let mut threads: Vec<ThreadSlot> = Vec::new();
    eval_in_module(
        &index,
        entry_body,
        args,
        &mut steps,
        max_steps,
        0,
        max_call_depth,
        host,
        &mut threads,
    )
}

#[allow(clippy::too_many_arguments)]
fn eval_in_module(
    index: &ModuleIndex<'_>,
    body: &Body,
    args: &[MirValue],
    steps: &mut usize,
    max_steps: usize,
    depth: usize,
    max_call_depth: usize,
    host: &mut dyn HostAdapter,
    threads: &mut Vec<ThreadSlot>,
) -> Result<MirValue, MirEvalError> {
    let mut hooks = ModuleHooks {
        index,
        body,
        host,
        threads,
        max_steps,
        depth,
        max_call_depth,
    };
    eval_frame(body, args, steps, max_steps, &mut hooks).map_err(|err| err.with_body_span(body))
}

struct ModuleHooks<'a, 'b> {
    index: &'a ModuleIndex<'a>,
    body: &'a Body,
    host: &'b mut dyn HostAdapter,
    threads: &'b mut Vec<ThreadSlot>,
    max_steps: usize,
    depth: usize,
    max_call_depth: usize,
}

impl FrameHooks for ModuleHooks<'_, '_> {
    fn call(
        &mut self,
        block: BasicBlockId,
        func: MirValue,
        call_args: Vec<MirValue>,
        destination: &Place,
        steps: &mut usize,
    ) -> Result<MirValue, MirEvalError> {
        match self.index.resolve_callee(self.body, block, func)? {
            Callee::Host(name) if name == "ae_callback_invoke" => callback_invoke(
                self.index,
                self.host,
                block,
                &call_args,
                steps,
                self.max_steps,
                self.depth,
                self.max_call_depth,
                self.threads,
            ),
            Callee::Host(name) if name == "dyn_call" => dyn_call(
                self.index,
                self.body,
                block,
                &call_args,
                steps,
                self.max_steps,
                self.depth,
                self.max_call_depth,
                self.host,
                self.threads,
            ),
                Callee::Host(name) if name == "thread_spawn" => thread_spawn(
                    self.index,
                    self.body,
                    block,
                    call_args,
                    steps,
                    self.max_steps,
                    self.depth,
                    self.max_call_depth,
                    self.host,
                    self.threads,
                ),
                Callee::Host(name)
                    if name == "task_spawn" || name == "scope_spawn" || name == "pool_spawn" =>
                {
                    task_spawn(self.host, block, &call_args)
                }
                Callee::Host(name) if name == "exec_run" || name == "pool_join" => exec_run(
                    self.index,
                    self.body,
                    block,
                    &call_args,
                    steps,
                    self.max_steps,
                    self.depth,
                    self.max_call_depth,
                    self.host,
                    self.threads,
                ),
            Callee::Host(name) if name == "thread_wait" => {
                thread_wait(block, &call_args, self.threads)
            }
            Callee::Host(name) if name == "ptr_drop_in_place" => {
                if let Some(pointee) = call_args.first().and_then(MirValue::ptr_get) {
                    super::drop::release_owned(
                        self.index,
                        self.body,
                        block,
                        pointee,
                        &mut |callee, drop_args| {
                            eval_in_module(
                                self.index,
                                callee,
                                &drop_args,
                                steps,
                                self.max_steps,
                                self.depth + 1,
                                self.max_call_depth,
                                self.host,
                                self.threads,
                            )
                        },
                    )?;
                }
                self.host.call(HostCall {
                    body: self.body,
                    block,
                    name: &name,
                    args: call_args,
                    destination,
                })
            }
            Callee::Host(name) => self.host.call(HostCall {
                body: self.body,
                block,
                name: &name,
                args: call_args,
                destination,
            }),
            Callee::Body(callee) => {
                let next_depth = self.depth + 1;
                if next_depth > self.max_call_depth {
                    return Err(MirEvalError::CallDepthExceeded {
                        limit: self.max_call_depth,
                    });
                }
                eval_in_module(
                    self.index,
                    callee,
                    &call_args,
                    steps,
                    self.max_steps,
                    next_depth,
                    self.max_call_depth,
                    self.host,
                    self.threads,
                )
            }
        }
    }

    fn drop(
        &mut self,
        block: BasicBlockId,
        place: &Place,
        slots: &mut [LocalSlot],
        steps: &mut usize,
    ) -> Result<(), MirEvalError> {
        if matches!(
            self.body.locals.get(place.local.index()).map(|decl| decl.ty),
            Some(ae_ty::TyKind::TaskScope)
        ) && place.projection.is_empty()
            && let Ok(value) = super::place::read_place(block, place, slots)
            && let MirValue::Int(id, _) = value.peel()
        {
            let _ = exec_run(
                self.index,
                self.body,
                block,
                &[MirValue::i64(id as i64)],
                steps,
                self.max_steps,
                self.depth,
                self.max_call_depth,
                self.host,
                self.threads,
            )?;
        }
        if matches!(
            self.body.locals.get(place.local.index()).map(|decl| decl.ty),
            Some(ae_ty::TyKind::Guard)
        ) && let Ok(value) = super::place::read_place(block, place, slots)
            && let MirValue::Int(id, _) = value.peel()
        {
            self.host.call(super::HostCall {
                body: self.body,
                block,
                name: "mutex_unlock",
                args: vec![MirValue::i64(id as i64)],
                destination: place,
            })?;
        }
        super::drop::run_drop(
            self.index,
            self.body,
            block,
            place,
            slots,
            &mut |callee, drop_args| {
                eval_in_module(
                    self.index,
                    callee,
                    &drop_args,
                    steps,
                    self.max_steps,
                    self.depth + 1,
                    self.max_call_depth,
                    self.host,
                    self.threads,
                )
            },
        )
    }
}

mod callbacks;
use callbacks::*;
