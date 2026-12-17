//! Variable reads and function/closure call invocation.

use std::collections::HashMap;

use super::super::*;

static MONO_ORIGIN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

pub(in super::super) fn read_var(
    locals: &HashMap<usize, Val>,
    caller_locals: &Option<&mut HashMap<usize, Val>>,
    id: usize,
    line: usize,
    col: usize,
) -> Result<Val, Flow> {
    match locals.get(&id) {
        Some(Val::Moved) => Err(trap("use of moved value", line, col)),
        Some(Val::Ref(target_id)) => {
            if let Some(caller) = caller_locals.as_ref()
                && let Some(v) = caller.get(target_id)
            {
                return Ok(v.clone());
            }
            Err(Flow::Trap(
                "internal: dangling reference in interpreter".to_owned(),
            ))
        }
        Some(v) => Ok(v.clone()),
        None => Err(Flow::Trap(format!("internal: uninitialized local v{id}"))),
    }
}

pub(in super::super) fn invoke_fn_val(
    env: &mut Env<'_>,
    val: Val,
    args: &[Argument],
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Result<Val, Flow> {
    let target_fn = match val {
        Val::FnPtr(fid) => fid,
        Val::Closure(cid) => env.program.ctx.closure_fn_id(cid),
        _ => {
            return Err(Flow::Trap(
                "internal: indirect call on non-function".to_owned(),
            ));
        }
    };
    invoke_call(env, target_fn, args, locals, caller_locals)
}

pub(in super::super) fn invoke_call(
    env: &mut Env<'_>,
    fn_id: usize,
    args: &[Argument],
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Result<Val, Flow> {
    if let Some(name) = env.program.ctx.extern_name(fn_id)
        && name == "ae_mono_ms"
        && args.is_empty()
    {
        let origin = MONO_ORIGIN.get_or_init(std::time::Instant::now);
        return Ok(Val::Int(
            origin.elapsed().as_millis().min(i64::MAX as u128) as i64
        ));
    }
    // Bit-preserving float transport used by Chan[f64] (B7) is a pure
    // primitive with no foreign body; the interpreter supplies it directly
    // instead of rejecting the extern.
    if let Some(name) = env.program.ctx.extern_name(fn_id)
        && let Some(Argument::Value(expression)) = args.first()
    {
        match name.as_str() {
            "ae_f64_bits" => {
                if let Val::Float(value) = eval_expr(env, expression, locals, caller_locals, true)?
                {
                    return Ok(Val::Int(value.to_bits() as i64));
                }
            }
            "ae_bits_f64" => {
                if let Val::Int(value) = eval_expr(env, expression, locals, caller_locals, true)? {
                    return Ok(Val::Float(f64::from_bits(value as u64)));
                }
            }
            _ => {}
        }
    }
    let callee = *env
        .fns
        .get(&fn_id)
        .ok_or_else(|| match env.program.ctx.extern_name(fn_id) {
            Some(name) => Flow::Trap(format!(
                "extern '{name}' cannot run in the interpreter; run the compiled program"
            )),
            None => Flow::Trap(format!("internal: missing fn #{fn_id}")),
        })?;
    let mut callee_locals: HashMap<usize, Val> = HashMap::new();
    let mut copy_backs: Vec<(usize, usize)> = Vec::new();
    let mut slot_copy_backs: Vec<(usize, usize)> = Vec::new();
    for ((param_id, param_ty), arg) in callee.params.iter().zip(args.iter()) {
        let val = match arg {
            Argument::Value(e) if matches!(param_ty, Type::SliceMut(_)) => {
                let owner_len = |locals: &HashMap<usize, Val>, slot: &usize| -> Result<i64, Flow> {
                    match locals.get(slot) {
                        Some(Val::VecI(values)) => Ok(values.len() as i64),
                        Some(Val::VecF(values)) => Ok(values.len() as i64),
                        Some(Val::VecS(values)) => Ok(values.len() as i64),
                        Some(Val::VecG(values)) => Ok(values.len() as i64),
                        Some(Val::Array(values)) => Ok(values.len() as i64),
                        Some(Val::Moved) => Err(trap("use of moved vector", 0, 0)),
                        _ => Err(Flow::Trap("internal: mutable slice source kind".to_owned())),
                    }
                };
                match e {
                    Expr::SliceOf(slot, Type::Vector(_), ..) => Val::SliceMutRef {
                        owner: *slot,
                        start: 0,
                        len: owner_len(locals, slot)?,
                    },
                    Expr::SliceRange(slot, Type::Vector(_), _, start_expr, end_expr, line, col) => {
                        let start = match eval_expr(env, start_expr, locals, caller_locals, false)?
                        {
                            Val::Int(n) => n,
                            _ => {
                                return Err(Flow::Trap(
                                    "internal: slice range bound type".to_owned(),
                                ));
                            }
                        };
                        let end = match eval_expr(env, end_expr, locals, caller_locals, false)? {
                            Val::Int(n) => n,
                            _ => {
                                return Err(Flow::Trap(
                                    "internal: slice range bound type".to_owned(),
                                ));
                            }
                        };
                        let len = owner_len(locals, slot)?;
                        if start < 0 || end < start || end > len {
                            return Err(trap("slice range out of bounds", *line, *col));
                        }
                        Val::SliceMutRef {
                            owner: *slot,
                            start,
                            len: end - start,
                        }
                    }
                    _ => eval_expr(env, e, locals, caller_locals, true)?,
                }
            }
            Argument::Value(e)
                if matches!(param_ty, Type::StructRef(_) | Type::StructMut(_)) =>
            {
                if let Expr::Variable(slot, ..) = e {
                    match locals.get(slot) {
                        Some(Val::Ref(target)) if matches!(param_ty, Type::StructMut(_)) => {
                            let value = caller_locals
                                .as_ref()
                                .and_then(|caller| caller.get(target).cloned())
                                .ok_or_else(|| {
                                    Flow::Trap("internal: dangling reference in interpreter".to_owned())
                                })?;
                            copy_backs.push((*param_id, *target));
                            value
                        }
                        Some(Val::Ref(_)) => read_var(locals, caller_locals, *slot, 0, 0)?,
                        Some(Val::Moved) => return Err(trap("use of moved value", 0, 0)),
                        Some(_) if matches!(param_ty, Type::StructMut(_)) => Val::Ref(*slot),
                        Some(_) => read_var(locals, caller_locals, *slot, 0, 0)?,
                        None => {
                            return Err(Flow::Trap(format!(
                                "internal: uninitialized local v{slot}"
                            )));
                        }
                    }
                } else {
                    eval_expr(env, e, locals, caller_locals, true)?
                }
            }
            Argument::Value(e) => eval_expr(env, e, locals, caller_locals, true)?,
            Argument::View(e) => eval_expr(env, e, locals, caller_locals, false)?,
            Argument::Borrow(slot, _) => {
                if matches!(param_ty, Type::StructMut(_)) {
                    if let Some(Val::Ref(target)) = locals.get(slot).cloned() {
                        let value = caller_locals
                            .as_ref()
                            .and_then(|caller| caller.get(&target).cloned())
                            .ok_or_else(|| {
                                Flow::Trap("internal: dangling reference in interpreter".to_owned())
                            })?;
                        copy_backs.push((*param_id, target));
                        value
                    } else {
                        Val::Ref(*slot)
                    }
                } else {
                    if matches!(param_ty, Type::MapRef(_) | Type::VectorRef(_)) {
                        slot_copy_backs.push((*param_id, *slot));
                    }
                    read_var(locals, caller_locals, *slot, 0, 0)?
                }
            }
            Argument::FnPtr(id, _) => Val::FnPtr(*id),
        };
        callee_locals.insert(*param_id, val);
    }
    let mut parent = Some(&mut *locals);
    let outcome = eval_stmts(env, &callee.body, &mut callee_locals, &mut parent);
    for (param_id, target) in &copy_backs {
        if let Some(value) = callee_locals.get(param_id)
            && let Some(caller) = caller_locals.as_mut()
        {
            caller.insert(*target, value.clone());
        }
    }
    for (param_id, slot) in &slot_copy_backs {
        if let Some(value) = callee_locals.get(param_id) {
            locals.insert(*slot, value.clone());
        }
    }
    match outcome {
        Flow::Return(v) => Ok(v),
        Flow::Next => Ok(Val::Int(0)),
        other => Err(other),
    }
}
