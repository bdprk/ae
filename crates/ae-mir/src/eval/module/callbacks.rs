use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn callback_invoke(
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
pub(super) fn dyn_call(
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

pub(super) fn task_spawn(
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
pub(super) fn exec_run(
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
        let node = super::super::host::new_task_node();
        let mut worker = host.clone_threaded().expect("threaded host");
        let bodies = index.bodies.to_vec();
        let send_args: Vec<_> = captures.iter().map(MirValue::to_send).collect();
        let worker_node = std::sync::Arc::clone(&node);
        joins.push(std::thread::spawn(move || {
            worker_node.wait_until(&[super::super::host::Turn::Run, super::super::host::Turn::Done]);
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
            worker_node.set(super::super::host::Turn::Done);
            result
        }));
        nodes.push(node);
    }
    let mut remaining = nodes.len();
    while remaining > 0 {
        remaining = 0;
        for node in &nodes {
            let turn = node.wait_until(&[
                super::super::host::Turn::Wait,
                super::super::host::Turn::Yielded,
                super::super::host::Turn::Done,
            ]);
            if turn == super::super::host::Turn::Done {
                continue;
            }
            remaining += 1;
            node.set(super::super::host::Turn::Run);
            let _ = node.wait_until(&[super::super::host::Turn::Yielded, super::super::host::Turn::Done]);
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
pub(super) fn thread_spawn(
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

pub(super) fn thread_wait(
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
