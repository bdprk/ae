//! Concurrency statements and cooperative task executor draining.

use std::collections::HashMap;

use super::super::*;

pub(super) fn eval_concurrency_stmt(
    env: &mut Env<'_>,
    stmt: &Statement,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Flow {
    match stmt {
        Statement::AtomicStore(handle, value) => {
            let cell = match eval_expr(env, handle, locals, caller_locals, false) {
                Ok(Val::Atomic(cell)) => cell,
                Ok(_) => return Flow::Trap("internal: cell_store on a non-handle".to_owned()),
                Err(flow) => return flow,
            };
            let stored = match eval_expr(env, value, locals, caller_locals, false) {
                Ok(Val::Int(n)) => n,
                Ok(_) => return Flow::Trap("internal: cell_store value".to_owned()),
                Err(flow) => return flow,
            };
            env.atomics[cell] = stored;
        }
        Statement::SharedSet(handle, value, _) => {
            let id = match eval_expr(env, handle, locals, caller_locals, false) {
                Ok(Val::Shared(id)) => id,
                Ok(_) => return Flow::Trap("internal: shared_set on a non-handle".to_owned()),
                Err(flow) => return flow,
            };
            let stored = match eval_expr(env, value, locals, caller_locals, false) {
                Ok(v) => v,
                Err(flow) => return flow,
            };
            env.shared[id] = stored;
        }
        Statement::ChanClose(handle) => {
            let id = match eval_expr(env, handle, locals, caller_locals, false) {
                Ok(Val::Chan(id)) => id,
                Ok(_) => return Flow::Trap("internal: chan_close on a non-handle".to_owned()),
                Err(flow) => return flow,
            };
            env.chans[id].2 = true;
        }
        Statement::TaskSpawn(ex, slots, _, cid, ..)
        | Statement::ScopeSpawn(ex, slots, _, cid, ..)
        | Statement::PoolSpawn(ex, slots, _, cid, ..) => {
            let eid = match eval_expr(env, ex, locals, caller_locals, false) {
                Ok(Val::Exec(id)) | Ok(Val::TaskScope(id)) | Ok(Val::Pool(id)) => id,
                Ok(_) => {
                    return Flow::Trap("internal: task/scope/pool spawn on a non-handle".to_owned())
                }
                Err(flow) => return flow,
            };
            let mut cap_vals = Vec::with_capacity(slots.len());
            for slot in slots {
                match eval_expr(env, slot, locals, caller_locals, true) {
                    Ok(v) => cap_vals.push(v),
                    Err(flow) => return flow,
                }
            }
            let fn_id = env.program.ctx.closure_fn_id(*cid);
            let Some(func) = env.fns.get(&fn_id).copied() else {
                return Flow::Trap(format!("internal: missing task closure fn #{fn_id}"));
            };
            let mut task_locals = HashMap::new();
            for ((pid, _), val) in func.params.iter().zip(cap_vals) {
                task_locals.insert(*pid, val);
            }
            let state = TaskState {
                locals: task_locals,
                stack: vec![TaskFrame::Block(func.body.clone(), 0)],
            };
            env.execs[eid].push_back(state);
        }
        Statement::TaskYield => {}
        Statement::PtrStore(id, value, ..) => {
            let pointer = match eval_expr(
                env,
                &Expr::Variable(*id, Type::Int(IntTy::I64), 0, 0),
                locals,
                caller_locals,
                false,
            ) {
                Ok(val) => val,
                Err(flow) => return flow,
            };
            let target = match pointer {
                Val::Ptr(slot) => slot,
                _ => {
                    return Flow::Trap("internal: pointer write through a non-pointer".to_owned())
                }
            };
            let written = match eval_expr(env, value, locals, caller_locals, false) {
                Ok(val) => val,
                Err(flow) => return flow,
            };
            locals.insert(target, written);
        }
        _ => return Flow::Trap("internal: unexpected concurrency statement".to_owned()),
    }
    Flow::Next
}

pub(in super::super) fn drain_exec_queue(env: &mut Env, eid: usize) -> Result<i64, Flow> {
    let mut completed: i64 = 0;
    while let Some(mut task) = env.execs[eid].pop_front() {
        let mut yielded = false;
        while let Some(frame) = task.stack.pop() {
            match frame {
                TaskFrame::Block(stmts, mut idx) => {
                    while idx < stmts.len() {
                        let stmt = &stmts[idx];
                        idx += 1;
                        match stmt {
                            Statement::TaskYield => {
                                task.stack.push(TaskFrame::Block(stmts, idx));
                                yielded = true;
                                break;
                            }
                            Statement::If(cond, then_b, else_b) => {
                                let b =
                                    match eval_expr(env, cond, &mut task.locals, &mut None, false) {
                                        Ok(Val::Bool(b)) => b,
                                        Ok(_) => {
                                            return Err(Flow::Trap(
                                                "internal: non-bool if condition".to_owned(),
                                            ))
                                        }
                                        Err(f) => return Err(f),
                                    };
                                let branch = if b { then_b.clone() } else { else_b.clone() };
                                task.stack.push(TaskFrame::Block(stmts, idx));
                                task.stack.push(TaskFrame::Block(branch, 0));
                                break;
                            }
                            Statement::While(cond, body) => {
                                let cond_c = cond.clone();
                                let body_c = body.clone();
                                task.stack.push(TaskFrame::Block(stmts, idx));
                                task.stack.push(TaskFrame::While(cond_c, body_c));
                                break;
                            }
                            other => {
                                match eval_stmts(
                                    env,
                                    std::slice::from_ref(other),
                                    &mut task.locals,
                                    &mut None,
                                ) {
                                    Flow::Next => {}
                                    Flow::Return(_) => {
                                        task.stack.clear();
                                        break;
                                    }
                                    Flow::Break => {
                                        while let Some(f) = task.stack.pop() {
                                            if matches!(f, TaskFrame::While(..)) {
                                                break;
                                            }
                                        }
                                        break;
                                    }
                                    Flow::Continue(_) => {
                                        break;
                                    }
                                    Flow::Exit(c) => return Err(Flow::Exit(c)),
                                    Flow::Trap(m) => return Err(Flow::Trap(m)),
                                }
                            }
                        }
                    }
                    if yielded {
                        break;
                    }
                }
                TaskFrame::While(cond, body) => {
                    let b = match eval_expr(env, &cond, &mut task.locals, &mut None, false) {
                        Ok(Val::Bool(b)) => b,
                        Ok(_) => {
                            return Err(Flow::Trap(
                                "internal: non-bool while condition".to_owned(),
                            ))
                        }
                        Err(f) => return Err(f),
                    };
                    if b {
                        task.stack.push(TaskFrame::While(cond, body.clone()));
                        task.stack.push(TaskFrame::Block(body, 0));
                    }
                }
            }
        }
        if yielded {
            env.execs[eid].push_back(task);
        } else {
            completed += 1;
        }
    }
    Ok(completed)
}
