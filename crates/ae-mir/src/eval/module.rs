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

#[allow(clippy::too_many_arguments)]
fn callback_invoke(
    index: &ModuleIndex<'_>,
    host: &mut dyn HostAdapter,
    block: BasicBlockId,
    args: &[MirValue],
    steps: &mut usize,
    max_steps: usize,
    depth: usize,
    max_call_depth: usize,
    threads: &mut Vec<ThreadSlot>,
) -> Result<MirValue, MirEvalError> {
    let callback = host.load_callback().ok_or_else(|| MirEvalError::AssertionFailed {
        block,
        message: "ae_callback_invoke called with no registered callback".to_string(),
    })?;
    let callee = index.resolve_callee(
        index.bodies.first().ok_or_else(|| MirEvalError::UnknownFunction {
            block,
            name: "ae_callback_invoke".to_string(),
        })?,
        block,
        callback,
    )?;
    match callee {
        Callee::Body(body) => eval_in_module(
            index,
            body,
            args,
            steps,
            max_steps,
            depth + 1,
            max_call_depth,
            host,
            threads,
        ),
        Callee::Host(name) => Err(MirEvalError::UnknownFunction { block, name }),
    }
}

#[allow(clippy::too_many_arguments)]
fn dyn_call(
    index: &ModuleIndex<'_>,
    body: &Body,
    block: BasicBlockId,
    args: &[MirValue],
    steps: &mut usize,
    max_steps: usize,
    depth: usize,
    max_call_depth: usize,
    host: &mut dyn HostAdapter,
    threads: &mut Vec<ThreadSlot>,
) -> Result<MirValue, MirEvalError> {
    let recv = args.first().map(MirValue::peel).ok_or_else(|| MirEvalError::TypeMismatch {
        block,
        detail: "dyn_call needs a receiver".to_string(),
    })?;
    let MirValue::Dyn { vtid, data } = recv else {
        return Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("dyn_call receiver is {recv:?}"),
        });
    };
    let mid = match args.get(2).map(MirValue::peel) {
        Some(MirValue::Int(v, _)) => v as usize,
        other => {
            return Err(MirEvalError::TypeMismatch {
                block,
                detail: format!("dyn_call method index is {other:?}"),
            });
        }
    };
    let vtable = body
        .meta.dyn_vtables
        .get(&vtid)
        .or_else(|| index.by_name.values().find_map(|b| b.meta.dyn_vtables.get(&vtid)))
        .ok_or_else(|| MirEvalError::UnsupportedFeature {
            block,
            detail: format!("vtable {vtid} missing"),
        })?;
    let method = vtable.methods.get(mid).ok_or_else(|| MirEvalError::UnsupportedFeature {
        block,
        detail: format!("vtable {vtid} has no method {mid}"),
    })?;
    let callee = index.by_def.get(&method.function).copied().ok_or_else(|| {
        MirEvalError::UnknownFunction {
            block,
            name: format!("fn#{}", method.function.0),
        }
    })?;
    let mut call_args = vec![*data];
    call_args.extend(args.iter().skip(3).cloned());
    let next_depth = depth + 1;
    if next_depth > max_call_depth {
        return Err(MirEvalError::CallDepthExceeded {
            limit: max_call_depth,
        });
    }
    eval_in_module(
        index,
        callee,
        &call_args,
        steps,
        max_steps,
        next_depth,
        max_call_depth,
        host,
        threads,
    )
}

fn task_spawn(
    host: &mut dyn HostAdapter,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let ex = match args.first().map(MirValue::peel) {
        Some(MirValue::Int(v, _)) => v as i64,
        _ => {
            return Err(MirEvalError::TypeMismatch {
                block,
                detail: "task_spawn needs an executor handle".to_string(),
            });
        }
    };
    let callable = args.get(1).cloned().ok_or_else(|| MirEvalError::TypeMismatch {
        block,
        detail: "task_spawn needs a callable".to_string(),
    })?;
    host.task_push(ex, callable, args.iter().skip(2).cloned().collect());
    Ok(MirValue::Unit)
}

#[allow(clippy::too_many_arguments)]
fn exec_run(
    index: &ModuleIndex<'_>,
    body: &Body,
    block: BasicBlockId,
    args: &[MirValue],
    steps: &mut usize,
    max_steps: usize,
    depth: usize,
    max_call_depth: usize,
    host: &mut dyn HostAdapter,
    threads: &mut Vec<ThreadSlot>,
) -> Result<MirValue, MirEvalError> {
    let ex = match args.first().map(MirValue::peel) {
        Some(MirValue::Int(v, _)) => v as i64,
        _ => 1,
    };
    let tasks = host.task_take_all(ex);
    let ran = tasks.len() as i64;
    if tasks.is_empty() {
        return Ok(MirValue::i64(0));
    }
    let Some(prototype) = host.clone_threaded() else {
        for (callable, captures) in tasks {
            match index.resolve_callee(body, block, callable)? {
                Callee::Body(callee) => {
                    eval_in_module(
                        index,
                        callee,
                        &captures,
                        steps,
                        max_steps,
                        depth + 1,
                        max_call_depth,
                        host,
                        threads,
                    )?;
                }
                Callee::Host(name) => {
                    return Err(MirEvalError::UnknownFunction { block, name });
                }
            }
        }
        return Ok(MirValue::i64(ran));
    };
    let _ = prototype;
    let mut nodes = Vec::new();
    let mut joins = Vec::new();
    for (callable, captures) in tasks {
        let entry = match index.resolve_callee(body, block, callable)? {
            Callee::Body(callee) => callee.name.clone(),
            Callee::Host(name) => {
                return Err(MirEvalError::UnknownFunction { block, name });
            }
        };
        let node = super::host::new_task_node();
        let mut worker = host.clone_threaded().expect("threaded host");
        let bodies = index.bodies.to_vec();
        let send_args: Vec<_> = captures.iter().map(MirValue::to_send).collect();
        let worker_node = std::sync::Arc::clone(&node);
        joins.push(std::thread::spawn(move || {
            worker_node.wait_until(&[super::host::Turn::Run, super::host::Turn::Done]);
            worker.bind_task(std::sync::Arc::clone(&worker_node));
            let args: Vec<MirValue> = send_args.into_iter().map(MirValue::from_send).collect();
            let result = eval_module_with_host(
                &bodies,
                &entry,
                &args,
                max_steps,
                max_call_depth,
                worker.as_mut(),
            )
            .map(|_| ())
            .map_err(|err| err.to_string());
            worker.unbind_task();
            worker_node.set(super::host::Turn::Done);
            result
        }));
        nodes.push(node);
    }
    let mut remaining = nodes.len();
    while remaining > 0 {
        remaining = 0;
        for node in &nodes {
            let turn = node.wait_until(&[
                super::host::Turn::Wait,
                super::host::Turn::Yielded,
                super::host::Turn::Done,
            ]);
            if turn == super::host::Turn::Done {
                continue;
            }
            remaining += 1;
            node.set(super::host::Turn::Run);
            let _ = node.wait_until(&[super::host::Turn::Yielded, super::host::Turn::Done]);
        }
    }
    for join in joins {
        match join.join() {
            Ok(Ok(())) => {}
            Ok(Err(message)) => {
                return Err(MirEvalError::AssertionFailed { block, message });
            }
            Err(_) => {
                return Err(MirEvalError::AssertionFailed {
                    block,
                    message: "task thread panicked".to_string(),
                });
            }
        }
    }
    Ok(MirValue::i64(ran))
}

#[allow(clippy::too_many_arguments)]
fn thread_spawn(
    index: &ModuleIndex<'_>,
    body: &Body,
    block: BasicBlockId,
    args: Vec<MirValue>,
    steps: &mut usize,
    max_steps: usize,
    depth: usize,
    max_call_depth: usize,
    host: &mut dyn HostAdapter,
    threads: &mut Vec<ThreadSlot>,
) -> Result<MirValue, MirEvalError> {
    let (callable, captures) = args.split_last().ok_or_else(|| MirEvalError::TypeMismatch {
        block,
        detail: "thread_spawn needs a callable".to_string(),
    })?;
    match index.resolve_callee(body, block, callable.clone())? {
        Callee::Body(callee) => {
            if let Some(mut worker) = host.clone_threaded() {
                let bodies = index.bodies.to_vec();
                let entry = callee.name.clone();
                let send_args: Vec<_> = captures.iter().map(MirValue::to_send).collect();
                let handle = std::thread::spawn(move || {
                    let args: Vec<MirValue> =
                        send_args.into_iter().map(MirValue::from_send).collect();
                    eval_module_with_host(
                        &bodies,
                        &entry,
                        &args,
                        max_steps,
                        max_call_depth,
                        worker.as_mut(),
                    )
                    .map(|value| value.to_send())
                    .map_err(|err| err.to_string())
                });
                threads.push(ThreadSlot::Join(handle));
                return Ok(MirValue::i64(threads.len() as i64));
            }
            let next_depth = depth + 1;
            if next_depth > max_call_depth {
                return Err(MirEvalError::CallDepthExceeded {
                    limit: max_call_depth,
                });
            }
            let value = eval_in_module(
                index,
                callee,
                captures,
                steps,
                max_steps,
                next_depth,
                max_call_depth,
                host,
                threads,
            )?;
            threads.push(ThreadSlot::Done(value));
            Ok(MirValue::i64(threads.len() as i64))
        }
        Callee::Host(name) => Err(MirEvalError::UnknownFunction { block, name }),
    }
}

fn thread_wait(
    block: BasicBlockId,
    args: &[MirValue],
    threads: &mut [ThreadSlot],
) -> Result<MirValue, MirEvalError> {
    let id = match args.first().map(MirValue::peel) {
        Some(MirValue::Int(v, _)) => v,
        other => {
            return Err(MirEvalError::TypeMismatch {
                block,
                detail: format!("thread_wait handle is {other:?}"),
            });
        }
    };
    if id < 1 || (id as usize) > threads.len() {
        return Err(MirEvalError::AssertionFailed {
            block,
            message: format!("invalid thread handle {id}"),
        });
    }
    match std::mem::replace(&mut threads[id as usize - 1], ThreadSlot::Done(MirValue::Unit)) {
        ThreadSlot::Done(value) => Ok(value),
        ThreadSlot::Join(handle) => match handle.join() {
            Ok(Ok(value)) => Ok(MirValue::from_send(value)),
            Ok(Err(err)) => Err(MirEvalError::AssertionFailed {
                block,
                message: err,
            }),
            Err(_) => Err(MirEvalError::AssertionFailed {
                block,
                message: "thread panicked".to_string(),
            }),
        },
    }
}
