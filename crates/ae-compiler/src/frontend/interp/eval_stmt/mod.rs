//! Statement evaluation, variable reads, calls and the task queue.

mod calls;
mod containers;
mod control;
mod map_put;
mod tasks;

use std::collections::HashMap;

use super::*;

pub(super) use calls::{invoke_call, invoke_fn_val, read_var};
pub(super) use tasks::drain_exec_queue;

pub(super) fn eval_stmts(
    env: &mut Env<'_>,
    stmts: &[Statement],
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Flow {
    for stmt in stmts {
        env.steps += 1;
        if env.steps > MAX_STEPS {
            return Flow::Trap("interpreter step limit exceeded".to_owned());
        }
        let flow = match stmt {
            Statement::Declare(id, expr) => {
                match eval_expr(env, expr, locals, caller_locals, true) {
                    Ok(v) => {
                        locals.insert(*id, v);
                        Flow::Next
                    }
                    Err(f) => f,
                }
            }
            Statement::DeclareFromField {
                dest: id,
                value: expr,
                field_move,
            } => {
                // ADR-0250: the field read clones its value into the
                // destination; only the moved leaf of the source struct is
                // marked Moved, so disjoint Copy fields stay readable and the
                // remaining fields release normally at scope exit.
                match eval_expr(env, expr, locals, caller_locals, false) {
                    Ok(v) => {
                        locals.insert(*id, v);
                        let updated = field_place_put(
                            locals,
                            caller_locals,
                            field_move.source,
                            &field_move.path,
                            Val::Moved,
                        );
                        if !updated {
                            locals.insert(field_move.source, Val::Moved);
                        }
                        Flow::Next
                    }
                    Err(f) => f,
                }
            }
            Statement::DeclareFromElement {
                dest: id,
                element_move,
                ..
            } => containers::eval_declare_from_element(
                env,
                *id,
                element_move,
                locals,
                caller_locals,
            ),
            Statement::Assign(id, expr, release_old) => {
                match eval_expr(env, expr, locals, caller_locals, true) {
                    Ok(v) => {
                        let old = locals.insert(*id, v);
                        if *release_old
                            && let Some(old) = old
                            && let Err(f) = release_val_inferred(env, old)
                        {
                            f
                        } else {
                            Flow::Next
                        }
                    }
                    Err(f) => f,
                }
            }
            Statement::AssignFromField {
                dest,
                value: expr,
                field_move,
            } => {
                match eval_expr(env, expr, locals, caller_locals, false) {
                    Ok(v) => {
                        let old = locals.insert(*dest, v);
                        let released = match old {
                            Some(old) => release_val_inferred(env, old),
                            None => Ok(()),
                        };
                        if let Err(f) = released {
                            f
                        } else {
                            mark_field_moved(locals, caller_locals, field_move);
                            Flow::Next
                        }
                    }
                    Err(f) => f,
                }
            }
            Statement::FieldStore(id, path, _, val_expr, _, field_move) => {
                let flow =
                    containers::eval_field_store(env, *id, path, val_expr, locals, caller_locals);
                if matches!(flow, Flow::Next)
                    && let Some(field_move) = field_move
                {
                    mark_field_moved(locals, caller_locals, field_move);
                }
                flow
            }
            Statement::Array(..)
            | Statement::Store(..)
            | Statement::StrVecPush(..)
            | Statement::GVecPush(..)
            | Statement::StrVecPop(..)
            | Statement::GVecPop(..)
            | Statement::VecPushField(..)
            | Statement::VecPopField(..)
            | Statement::VecStoreField(..)
            | Statement::VecSortField(..)
            | Statement::MapPut(..)
            | Statement::StrVecStore(..)
            | Statement::SliceStore(..)
            | Statement::GVecStore(..)
            | Statement::Sort(..)
            | Statement::Reverse(..)
            | Statement::VecSwap(..)
            | Statement::VecInsert(..)
            | Statement::VecRemoveAt(..) => containers::eval_container_stmt(env, stmt, locals, caller_locals),
            Statement::ForTokens(..)
            | Statement::If(..)
            | Statement::While(..)
            | Statement::For(..)
            | Statement::Match(..)
            | Statement::Return(..)
            | Statement::ReturnField { .. }
            | Statement::Exit(..)
            | Statement::Propagate(..)
            | Statement::Break
            | Statement::Continue(_)
            | Statement::Unsafe(_) => control::eval_control_stmt(env, stmt, locals, caller_locals),
            Statement::Print(printed) => eval_print(env, printed, locals, caller_locals),
            Statement::Assert(cond, line, col) => {
                match eval_expr(env, cond, locals, caller_locals, false) {
                    Ok(Val::Bool(true)) => Flow::Next,
                    Ok(Val::Bool(false)) => trap("assertion failed", *line, *col),
                    Ok(_) => Flow::Trap("internal: assert non-bool".to_owned()),
                    Err(f) => f,
                }
            }
            Statement::Frees(frees) => match release_frees(env, locals, frees) {
                Ok(()) => Flow::Next,
                Err(f) => f,
            },
            Statement::AtomicStore(..)
            | Statement::SharedSet(..)
            | Statement::ChanClose(..)
            | Statement::TaskSpawn(..)
            | Statement::ScopeSpawn(..)
            | Statement::PoolSpawn(..)
            | Statement::TaskYield
            | Statement::PtrStore(..) => tasks::eval_concurrency_stmt(env, stmt, locals, caller_locals),
            _ => Flow::Trap("unsupported statement in MIR interpreter".to_owned()),
        };
        if !matches!(flow, Flow::Next) {
            return flow;
        }
    }
    Flow::Next
}

fn mark_field_moved(
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
    field_move: &FieldMove,
) {
    let updated = field_place_put(
        locals,
        caller_locals,
        field_move.source,
        &field_move.path,
        Val::Moved,
    );
    if !updated {
        locals.insert(field_move.source, Val::Moved);
    }
}

fn eval_print(
    env: &mut Env<'_>,
    printed: &Printed,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Flow {
    match printed {
        Printed::Text(t) => {
            env.out.push_str(&unescape_str(t));
            env.out.push('\n');
            Flow::Next
        }
        Printed::Expr(e) => match eval_expr(env, e, locals, caller_locals, false) {
            Ok(v) => {
                env.out.push_str(&format_val(&v));
                env.out.push('\n');
                Flow::Next
            }
            Err(f) => f,
        },
    }
}
