//! Pointer, networking-trap, thread/task/channel/atomic/mutex concurrency expressions.

use std::collections::HashMap;

use super::super::*;

pub(super) fn eval_concurrency_expr(
    env: &mut Env<'_>,
    expr: &Expr,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
    moving: bool,
) -> Result<Val, Flow> {
    match expr {
        Expr::BorrowAs(operand, mutable, ..) => match &**operand {
            Expr::Variable(id, ..) => Ok(Val::Ptr(*id)),
            _ if !*mutable => eval_expr(env, operand, locals, caller_locals, false),
            _ => Err(Flow::Trap(
                "mutable field borrows cannot run in the interpreter; run the compiled program".to_owned(),
            )),
        },
        Expr::PtrCast(operand, ..) => match eval_expr(env, operand, locals, caller_locals, moving)?
        {
            Val::Usize(addr) => Ok(Val::Ptr(addr.wrapping_sub(0x1000))),
            other => Ok(other),
        },
        Expr::PtrOffset(..) => Err(Flow::Trap(
            "pointer arithmetic cannot run in the interpreter; run the compiled program".to_owned(),
        )),
        Expr::PtrDropInPlace(pointer, pointee, ..) => {
            match eval_expr(env, pointer, locals, caller_locals, false)? {
                Val::Ptr(_)
                    if matches!(
                        pointee,
                        Type::String | Type::Vector(_) | Type::MapOf(_) | Type::Struct(_) | Type::Enum(..)
                    ) =>
                {
                    Err(Flow::Trap(
                        "ptr_drop_in_place on an owned pointee cannot run in the interpreter; run the compiled program"
                            .to_owned(),
                    ))
                }
                Val::Ptr(_) | Val::NullPtr => Ok(Val::Int(0)),
                _ => Err(Flow::Trap("internal: drop of a non-pointer".to_owned())),
            }
        }
        Expr::PtrWrite(pointer, value, pointee, ..) => {
            let target = match eval_expr(env, pointer, locals, caller_locals, false)? {
                Val::Ptr(slot) => slot,
                Val::NullPtr => return Err(Flow::Trap("ptr_write through null".to_owned())),
                _ => {
                    return Err(Flow::Trap(
                        "internal: ptr_write through a non-pointer".to_owned(),
                    ));
                }
            };
            let written = eval_expr(env, value, locals, caller_locals, true)?;
            if pointee.owned()
                && let Expr::Variable(source, ..) = &**value
            {
                locals.insert(*source, Val::Moved);
            }
            locals.insert(target, written);
            Ok(Val::Int(0))
        }
        Expr::PtrNull(..) => Ok(Val::NullPtr),
        Expr::PtrIsNull(pointer) => Ok(Val::Bool(matches!(
            eval_expr(env, pointer, locals, caller_locals, false)?,
            Val::NullPtr
        ))),
        Expr::DerefPtr(pointer, ..) => {
            match eval_expr(env, pointer, locals, caller_locals, false)? {
                Val::Ptr(slot) => match locals.get(&slot).cloned() {
                    Some(Val::Moved) => {
                        Err(trap("reading through a pointer to a moved value", 0, 0))
                    }
                    Some(value) => Ok(value),
                    None => Err(Flow::Trap("internal: pointer target vanished".to_owned())),
                },
                _ => Err(Flow::Trap("internal: deref of a non-pointer".to_owned())),
            }
        }
        Expr::TcpListen(..)
        | Expr::TcpAccept(..)
        | Expr::TcpConnect(..)
        | Expr::TcpSend(..)
        | Expr::TcpRecv(..)
        | Expr::TcpRecvExact(..)
        | Expr::TcpRecvTimeout(..)
        | Expr::TcpSetNonblocking(..)
        | Expr::TcpWaitRead(..)
        | Expr::TcpTryRecv(..)
        | Expr::TcpAcceptTimeout(..)
        | Expr::TcpShutdownWrite(..)
        | Expr::TcpClose(..)
        | Expr::TlsConnect(..)
        | Expr::TlsSend(..)
        | Expr::TlsRecv(..)
        | Expr::TlsClose(..)
        | Expr::TermRawOn(..)
        | Expr::TermRawOff(..)
        | Expr::TermReadKey(..)
        | Expr::TermCols(..)
        | Expr::TermRows(..)
        | Expr::ProcSpawn(..)
        | Expr::ProcSpawnPty(..)
        | Expr::ProcPtyResize(..)
        | Expr::ProcRead(..)
        | Expr::ProcWrite(..)
        | Expr::ProcWait(..)
        | Expr::ProcKill(..)
        | Expr::ProcClose(..)
        | Expr::PluginOpen(..)
        | Expr::PluginCall(..)
        | Expr::PluginClose(..)
        | Expr::LockFile(..)
        | Expr::UnlockFile(..)
        | Expr::TcpPort(..)
        | Expr::TcpRecvQueued(..)
        | Expr::UdpBind(..)
        | Expr::UdpPort(..)
        | Expr::UdpSendTo(..)
        | Expr::UdpRecvFrom(..)
        | Expr::UdpRecvTimeout(..) => Err(Flow::Trap(
            "network calls cannot run in the interpreter; run the compiled program".to_owned(),
        )),
        Expr::Spawn(slots, callable, ..) => {
            let mut args = slots
                .iter()
                .map(|slot| Argument::Value(slot.clone()))
                .collect::<Vec<_>>();
            let outcome = match &**callable {
                Expr::ClosureLit(cid) => {
                    for (outer_id, hidden) in env.program.ctx.closure_borrow_captures(*cid) {
                        match hidden {
                            Type::StrView => args.push(Argument::View(Expr::Variable(
                                outer_id,
                                Type::String,
                                0,
                                0,
                            ))),
                            _ => args.push(Argument::Borrow(
                                outer_id,
                                matches!(hidden, Type::VectorRef(_)),
                            )),
                        }
                    }
                    invoke_call(
                        env,
                        env.program.ctx.closure_fn_id(*cid),
                        &args,
                        locals,
                        caller_locals,
                    )
                }
                Expr::Variable(_, Type::Closure(cid), ..) => {
                    for (outer_id, hidden) in env.program.ctx.closure_borrow_captures(*cid) {
                        match hidden {
                            Type::StrView => args.push(Argument::View(Expr::Variable(
                                outer_id,
                                Type::String,
                                0,
                                0,
                            ))),
                            _ => args.push(Argument::Borrow(
                                outer_id,
                                matches!(hidden, Type::VectorRef(_)),
                            )),
                        }
                    }
                    invoke_call(
                        env,
                        env.program.ctx.closure_fn_id(*cid),
                        &args,
                        locals,
                        caller_locals,
                    )
                }
                Expr::Variable(id, Type::Fn(_), ..) => {
                    let target = match read_var(locals, caller_locals, *id, 0, 0)? {
                        Val::FnPtr(fid) => fid,
                        _ => {
                            return Err(Flow::Trap(
                                "internal: spawn of a non-function value".to_owned(),
                            ));
                        }
                    };
                    invoke_call(env, target, &args, locals, caller_locals)
                }
                _ => return Err(Flow::Trap("internal: spawn callable shape".to_owned())),
            };
            let stored = match outcome {
                Ok(value) => Ok(value),
                Err(Flow::Trap(message)) => Err(Flow::Trap(message)),
                Err(other) => return Err(other),
            };
            env.threads.push(Some(stored));
            Ok(Val::Thread(env.threads.len() - 1))
        }
        Expr::Wait(handle, ..) => match eval_expr(env, handle, locals, caller_locals, true)? {
            Val::Thread(seq) => match env.threads[seq].take() {
                Some(Ok(value)) => Ok(value),
                Some(Err(flow)) => Err(flow),
                None => Err(Flow::Trap(
                    "internal: thread value already taken".to_owned(),
                )),
            },
            _ => Err(Flow::Trap("internal: wait on a non-handle".to_owned())),
        },
        Expr::AtomicNew(value) => {
            let seed = match eval_expr(env, value, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: cell_new seed".to_owned())),
            };
            env.atomics.push(seed);
            Ok(Val::Atomic(env.atomics.len() - 1))
        }
        Expr::AtomicLoad(handle) => match eval_expr(env, handle, locals, caller_locals, false)? {
            Val::Atomic(cell) => Ok(Val::Int(env.atomics[cell])),
            _ => Err(Flow::Trap("internal: cell_load on a non-handle".to_owned())),
        },
        Expr::AtomicAdd(handle, value) => {
            let cell = match eval_expr(env, handle, locals, caller_locals, false)? {
                Val::Atomic(cell) => cell,
                _ => return Err(Flow::Trap("internal: cell_add on a non-handle".to_owned())),
            };
            let delta = match eval_expr(env, value, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: cell_add delta".to_owned())),
            };
            let old_value = env.atomics[cell];
            env.atomics[cell] = env.atomics[cell].wrapping_add(delta);
            Ok(Val::Int(old_value))
        }
        Expr::AtomicCas(handle, expect, new) => {
            let cell = match eval_expr(env, handle, locals, caller_locals, false)? {
                Val::Atomic(cell) => cell,
                _ => return Err(Flow::Trap("internal: cell_cas on a non-handle".to_owned())),
            };
            let expected = match eval_expr(env, expect, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: cell_cas expected".to_owned())),
            };
            let replacement = match eval_expr(env, new, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: cell_cas replacement".to_owned())),
            };
            if env.atomics[cell] == expected {
                env.atomics[cell] = replacement;
                Ok(Val::Bool(true))
            } else {
                Ok(Val::Bool(false))
            }
        }
        Expr::SharedNew(value, _) => {
            let v = eval_expr(env, value, locals, caller_locals, false)?;
            env.shared.push(v);
            Ok(Val::Shared(env.shared.len() - 1))
        }
        Expr::SharedGet(handle, _) => match eval_expr(env, handle, locals, caller_locals, false)? {
            Val::Shared(id) => Ok(env.shared[id].clone()),
            _ => Err(Flow::Trap(
                "internal: shared_get on a non-handle".to_owned(),
            )),
        },
        Expr::MutexNew => Ok(Val::Mutex),
        Expr::MutexLock(handle) => match eval_expr(env, handle, locals, caller_locals, false)? {
            Val::Mutex => Ok(Val::Guard),
            _ => Err(Flow::Trap(
                "internal: mutex_lock on a non-handle".to_owned(),
            )),
        },
        Expr::ChanNew(cap) => {
            let c = match eval_expr(env, cap, locals, caller_locals, false)? {
                Val::Int(n) if n >= 0 => n,
                Val::Int(_) => {
                    return Err(Flow::Trap(
                        "chan_new capacity must be non-negative".to_owned(),
                    ));
                }
                _ => return Err(Flow::Trap("internal: chan_new capacity".to_owned())),
            };
            env.chans
                .push((std::collections::VecDeque::new(), c, false));
            Ok(Val::Chan(env.chans.len() - 1))
        }
        Expr::ExecNew => {
            env.execs.push(std::collections::VecDeque::new());
            Ok(Val::Exec(env.execs.len() - 1))
        }
        Expr::ExecRun(ex) => {
            let eid = match eval_expr(env, ex, locals, caller_locals, false)? {
                Val::Exec(id) => id,
                _ => return Err(Flow::Trap("internal: exec_run on a non-exec".to_owned())),
            };
            let completed = drain_exec_queue(env, eid)?;
            Ok(Val::Int(completed))
        }
        Expr::ScopeNew => {
            env.execs.push(std::collections::VecDeque::new());
            Ok(Val::TaskScope(env.execs.len() - 1))
        }
        Expr::PoolNew(n) => {
            let _ = eval_expr(env, n, locals, caller_locals, false)?;
            env.execs.push(std::collections::VecDeque::new());
            Ok(Val::Pool(env.execs.len() - 1))
        }
        Expr::PoolJoin(p) => {
            let pid = match eval_expr(env, p, locals, caller_locals, false)? {
                Val::Pool(id) => id,
                _ => return Err(Flow::Trap("internal: pool_join on non-pool".to_owned())),
            };
            let completed = drain_exec_queue(env, pid)?;
            Ok(Val::Int(completed))
        }
        Expr::ChanSend(ch, val) => {
            let id = match eval_expr(env, ch, locals, caller_locals, false)? {
                Val::Chan(id) => id,
                _ => return Err(Flow::Trap("internal: chan_send on a non-handle".to_owned())),
            };
            let v = match eval_expr(env, val, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: chan_send value".to_owned())),
            };
            let (buf, _cap, closed) = &mut env.chans[id];
            if *closed {
                Ok(Val::Bool(false))
            } else {
                buf.push_back(v);
                Ok(Val::Bool(true))
            }
        }
        Expr::ChanTrySend(ch, val) => {
            let id = match eval_expr(env, ch, locals, caller_locals, false)? {
                Val::Chan(id) => id,
                _ => {
                    return Err(Flow::Trap(
                        "internal: chan_try_send on a non-handle".to_owned(),
                    ));
                }
            };
            let v = match eval_expr(env, val, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: chan_try_send value".to_owned())),
            };
            let (buf, cap, closed) = &mut env.chans[id];
            if *closed || *cap <= 0 || (buf.len() as i64) >= *cap {
                Ok(Val::Bool(false))
            } else {
                buf.push_back(v);
                Ok(Val::Bool(true))
            }
        }
        Expr::ChanRecv(ch) => {
            let id = match eval_expr(env, ch, locals, caller_locals, false)? {
                Val::Chan(id) => id,
                _ => return Err(Flow::Trap("internal: chan_recv on a non-handle".to_owned())),
            };
            let (buf, _cap, _closed) = &mut env.chans[id];
            Ok(Val::Int(buf.pop_front().unwrap_or(0)))
        }
        Expr::ChanSelect(c1, c2) => {
            let id1 = match eval_expr(env, c1, locals, caller_locals, false)? {
                Val::Chan(id) => id,
                _ => {
                    return Err(Flow::Trap(
                        "internal: chan_select on a non-handle".to_owned(),
                    ));
                }
            };
            let id2 = match eval_expr(env, c2, locals, caller_locals, false)? {
                Val::Chan(id) => id,
                _ => {
                    return Err(Flow::Trap(
                        "internal: chan_select on a non-handle".to_owned(),
                    ));
                }
            };
            let closed1 = env.chans[id1].2;
            let closed2 = env.chans[id2].2;
            let ready1 = !env.chans[id1].0.is_empty();
            let ready2 = !env.chans[id2].0.is_empty();
            if closed1 {
                Ok(Val::Int(0))
            } else if closed2 {
                Ok(Val::Int(1))
            } else if ready1 {
                Ok(Val::Int(0))
            } else if ready2 {
                Ok(Val::Int(1))
            } else {
                Ok(Val::Int(0))
            }
        }
        _ => Err(Flow::Trap(
            "internal: unexpected concurrency expression".to_owned(),
        )),
    }
}
