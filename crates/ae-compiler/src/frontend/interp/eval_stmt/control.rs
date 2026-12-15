//! Control-flow statement evaluation (branches, loops, match, returns, exits).

use std::collections::HashMap;

use super::super::*;

pub(super) fn eval_control_stmt(
    env: &mut Env<'_>,
    stmt: &Statement,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Flow {
    match stmt {
        Statement::ForTokens(cursor, elem, body, ..) => {
            let (base, sep) = match locals.get(cursor) {
                Some(Val::Tokens { base, sep }) => (Rc::clone(base), Rc::clone(sep)),
                _ => return Flow::Trap("internal: for-tokens cursor".to_owned()),
            };
            let mut offset = 0;
            while offset < base.len() {
                let rest = &base[offset..];
                let token = match rest.find(sep.as_ref()) {
                    Some(relative) => {
                        offset += relative + sep.len();
                        &rest[..relative]
                    }
                    None => {
                        offset = base.len();
                        rest
                    }
                };
                locals.insert(*elem, Val::Str(token.to_owned()));
                match eval_stmts(env, body, locals, caller_locals) {
                    Flow::Next | Flow::Continue(0) => {}
                    Flow::Continue(d) => return Flow::Continue(d - 1),
                    Flow::Break => break,
                    other => return other,
                }
            }
            Flow::Next
        }
        Statement::If(cond, yes, no) => {
            let b = match eval_expr(env, cond, locals, caller_locals, false) {
                Ok(Val::Bool(b)) => b,
                Ok(_) => return Flow::Trap("internal: if condition non-bool".to_owned()),
                Err(f) => return f,
            };
            if b {
                eval_stmts(env, yes, locals, caller_locals)
            } else {
                eval_stmts(env, no, locals, caller_locals)
            }
        }
        Statement::While(cond, body) => {
            loop {
                let b = match eval_expr(env, cond, locals, caller_locals, false) {
                    Ok(Val::Bool(b)) => b,
                    Ok(_) => return Flow::Trap("internal: while condition non-bool".to_owned()),
                    Err(f) => return f,
                };
                if !b {
                    break;
                }
                match eval_stmts(env, body, locals, caller_locals) {
                    Flow::Next | Flow::Continue(0) => continue,
                    Flow::Continue(d) => return Flow::Continue(d - 1),
                    Flow::Break => break,
                    other => return other,
                }
            }
            Flow::Next
        }
        Statement::For(var, end_var, body, _label, line, col) => {
            loop {
                let counter = match read_var(locals, caller_locals, *var, *line, *col) {
                    Ok(Val::Int(n)) => n,
                    Ok(_) => return Flow::Trap("internal: for counter non-int".to_owned()),
                    Err(f) => return f,
                };
                let limit = match read_var(locals, caller_locals, *end_var, *line, *col) {
                    Ok(Val::Int(n)) => n,
                    Ok(_) => return Flow::Trap("internal: for limit non-int".to_owned()),
                    Err(f) => return f,
                };
                if counter >= limit {
                    break;
                }
                match eval_stmts(env, body, locals, caller_locals) {
                    Flow::Next | Flow::Continue(0) => {}
                    Flow::Continue(d) => return Flow::Continue(d - 1),
                    Flow::Break => break,
                    other => return other,
                }
                match counter.checked_add(1) {
                    Some(n) => {
                        locals.insert(*var, Val::Int(n));
                    }
                    None => return trap("integer overflow", *line, *col),
                }
            }
            Flow::Next
        }
        Statement::Match(subject, _, arms) => {
            let subject_val = match read_var(locals, caller_locals, *subject, 0, 0) {
                Ok(v @ Val::Enum(..)) => v,
                Ok(_) => return Flow::Trap("internal: match subject not enum".to_owned()),
                Err(f) => return f,
            };
            for arm in arms {
                if interp_pattern_matches(&arm.pattern, &subject_val) {
                    for (bind_id, _, path) in &arm.bindings {
                        if let Some(p) = interp_extract_path(&subject_val, path) {
                            locals.insert(*bind_id, p.clone());
                        }
                    }
                    return eval_stmts(env, &arm.body, locals, caller_locals);
                }
            }
            Flow::Next
        }
        Statement::Return(expr, frees) => {
            let res = match eval_expr(env, expr, locals, caller_locals, true) {
                Ok(v) => v,
                Err(f) => return f,
            };
            if let Err(f) = release_frees(env, locals, frees) {
                return f;
            }
            Flow::Return(res)
        }
        Statement::ReturnField {
            value: expr,
            field_move,
            frees,
        } => {
            let res = match eval_expr(env, expr, locals, caller_locals, true) {
                Ok(v) => v,
                Err(f) => return f,
            };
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
            if let Err(f) = release_frees(env, locals, frees) {
                return f;
            }
            Flow::Return(res)
        }
        Statement::Exit(expr, frees) => {
            let code = match eval_expr(env, expr, locals, caller_locals, false) {
                Ok(Val::Int(code)) => (code & 0xFF) as u8,
                Ok(_) => 1,
                Err(f) => return f,
            };
            if let Err(f) = release_frees(env, locals, frees) {
                return f;
            }
            Flow::Exit(code)
        }
        Statement::Propagate(expr, _, _, binding, frees, target) => {
            let value = match eval_expr(env, expr, locals, caller_locals, false) {
                Ok(v) => v,
                Err(f) => return f,
            };
            match value {
                Val::Enum(eid, vidx, payloads) if vidx != 0 => {
                    if let Err(f) = release_frees(env, locals, frees) {
                        return f;
                    }
                    match target {
                        PropagationTarget::Same => Flow::Return(Val::Enum(eid, vidx, payloads)),
                        PropagationTarget::ErrorContextFromString {
                            target_ty,
                            struct_id,
                            context,
                            ..
                        } => {
                            let Type::Enum(_, target_eid) = *target_ty else {
                                return Flow::Trap("internal: error conversion target".to_owned());
                            };
                            let Some(message) = payloads.first().cloned() else {
                                return Flow::Trap("internal: error conversion payload".to_owned());
                            };
                            let fields = HashMap::from([
                                ("code".to_owned(), Val::Int(0)),
                                ("message".to_owned(), message),
                                ("context".to_owned(), Val::Str(context.clone())),
                            ]);
                            Flow::Return(Val::Enum(
                                target_eid,
                                1,
                                vec![Val::Struct(*struct_id, fields)],
                            ))
                        }
                        PropagationTarget::FromFn {
                            target_ty,
                            source_error,
                            fn_id,
                            ..
                        } => {
                            let Type::Enum(_, target_eid) = *target_ty else {
                                return Flow::Trap("internal: error conversion target".to_owned());
                            };
                            let Some(payload) = payloads.first().cloned() else {
                                return Flow::Trap("internal: error conversion payload".to_owned());
                            };
                            let mut arg_locals = HashMap::from([(0usize, payload)]);
                            let arg = [Argument::Value(Expr::Variable(0, *source_error, 0, 0))];
                            match invoke_call(env, *fn_id, &arg, &mut arg_locals, &mut None) {
                                Ok(converted) => {
                                    Flow::Return(Val::Enum(target_eid, 1, vec![converted]))
                                }
                                Err(flow) => flow,
                            }
                        }
                    }
                }
                Val::Enum(_, _, payloads) => {
                    if let (Some((id, _)), Some(payload)) = (binding, payloads.first()) {
                        locals.insert(*id, payload.clone());
                    }
                    Flow::Next
                }
                _ => Flow::Trap("internal: propagate subject".to_owned()),
            }
        }
        Statement::Break => Flow::Break,
        Statement::Continue(_) => Flow::Continue(0),
        Statement::Unsafe(inner) => eval_stmts(env, inner, locals, caller_locals),
        _ => Flow::Trap("internal: unexpected control statement".to_owned()),
    }
}
