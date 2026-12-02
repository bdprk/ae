//! Statement evaluation, variable reads, calls and the task queue.

use super::*;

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
        match stmt {
            Statement::Declare(id, expr) => {
                match eval_expr(env, expr, locals, caller_locals, true) {
                    Ok(v) => { locals.insert(*id, v); }
                    Err(f) => return f,
                }
            }
            Statement::DeclareFromField { dest: id, value: expr, field_move } => {
                // ADR-0250: the field read clones its value into the
                // destination; only the moved leaf of the source struct is
                // marked Moved, so disjoint Copy fields stay readable and the
                // remaining fields release normally at scope exit.
                match eval_expr(env, expr, locals, caller_locals, false) {
                    Ok(v) => {
                        locals.insert(*id, v);
                        let updated = field_place_put(locals, caller_locals, field_move.source, &field_move.path, Val::Moved);
                        if !updated { locals.insert(field_move.source, Val::Moved); }
                    }
                    Err(f) => return f,
                }
            }
            Statement::DeclareFromElement { dest: id, element_move, .. } => {
                let ElementMove { source, index, line, column, .. } = element_move;
                // ADR-0250 vector rung: the element value moves into the
                // destination and its slot is emptied; the vector keeps its
                // length and every other element. A string slot becomes the
                // empty string (the compiled backends zero the header), a
                // generic slot becomes `Moved`, which traps on a later read.
                let idx = match eval_expr(env, index, locals, caller_locals, false) {
                    Ok(Val::Int(n)) => n,
                    Ok(_) => return Flow::Trap("internal: vector index type".to_owned()),
                    Err(f) => return f,
                };
                let moved = match locals.get_mut(source) {
                    Some(Val::VecS(values)) => {
                        if idx < 0 || (idx as usize) >= values.len() {
                            return trap("array index out of bounds", *line, *column);
                        }
                        Val::Str(std::mem::take(&mut values[idx as usize]))
                    }
                    Some(Val::VecG(values)) => {
                        if idx < 0 || (idx as usize) >= values.len() {
                            return trap("array index out of bounds", *line, *column);
                        }
                        std::mem::replace(&mut values[idx as usize], Val::Moved)
                    }
                    _ => return Flow::Trap("internal: element move on a non-vector".to_owned()),
                };
                locals.insert(*id, moved);
            }
            Statement::Assign(id, expr, release_old) => {
                let v = match eval_expr(env, expr, locals, caller_locals, true) {
                    Ok(v) => v,
                    Err(f) => return f,
                };
                let old = locals.insert(*id, v);
                if *release_old
                    && let Some(old) = old
                        && let Err(f) = release_val_inferred(env, old) { return f; }
            }
            Statement::Array(id, exprs, _) => {
                let mut items = Vec::with_capacity(exprs.len());
                for e in exprs {
                    match eval_expr(env, e, locals, caller_locals, false) {
                        Ok(val) => items.push(val),
                        Err(f) => return f,
                    }
                }
                locals.insert(*id, Val::Array(items));
            }
            Statement::Store(id, len, idx_expr, val_expr, line, col, _) => {
                let idx = match eval_expr(env, idx_expr, locals, caller_locals, false) {
                    Ok(Val::Int(n)) => n,
                    Ok(_) => return Flow::Trap("internal: index not i64".to_owned()),
                    Err(f) => return f,
                };
                let val = match eval_expr(env, val_expr, locals, caller_locals, false) {
                    Ok(v) => v,
                    Err(f) => return f,
                };
                if idx < 0 || (idx as usize) >= *len {
                    return trap("array index out of bounds", *line, *col);
                }
                if let Some(Val::Array(arr)) = locals.get_mut(id) {
                    arr[idx as usize] = val;
                }
            }
            Statement::FieldStore(id, path, _, val_expr, _through_ptr) => {
                let val = match eval_expr(env, val_expr, locals, caller_locals, true) {
                    Ok(v) => v,
                    Err(f) => return f,
                };
                // The write lands where the storage is. A slot holding a
                // reference is written through to the lender's frame —
                // whatever the statement's flag says, because the flag's
                // provenance varies with the parse — and the direct case
                // writes the owning slot. The ref-through branch consumes
                // the value; the direct branch clones it, because only one
                // of the two runs.
                let ref_target = match locals.get(id).cloned() {
                    Some(Val::Ref(target_id)) => Some(target_id),
                    _ => None,
                };
                let mut wrote = false;
                if let Some(target_id) = ref_target
                    && let Some(caller) = caller_locals.as_mut()
                        && let Some(Val::Struct(_, fields)) = caller.get_mut(&target_id) {
                            wrote = insert_field_path(fields, path, val.clone());
                        }
                if !wrote
                    && let Some(Val::Struct(_, fields)) = locals.get_mut(id) {
                        insert_field_path(fields, path, val);
                    }
            }
            Statement::StrVecPush(id, val_expr, line, col, _) => {
                let val = match eval_expr(env, val_expr, locals, caller_locals, false) {
                    Ok(Val::Str(s)) => s,
                    Ok(_) => return Flow::Trap("internal: strvec push type".to_owned()),
                    Err(f) => return f,
                };
                match locals.get_mut(id) {
                    Some(Val::VecS(v)) => v.push(val),
                    Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: strvec push on non-vec".to_owned()),
                }
            }
            Statement::GVecPush(id, val_expr, elem_ty, line, col) => {
                // An owned element moves into the vector, so the source slot
                // is consumed (the compiled side forfeits it).
                let moving = is_owned_type(*elem_ty, &env.program.structs, &env.program.enums);
                let val = match eval_expr(env, val_expr, locals, caller_locals, moving) {
                    Ok(v) => v,
                    Err(f) => return f,
                };
                match locals.get_mut(id) {
                    Some(Val::VecI(v)) => match val {
                        Val::Int(n) => v.push(n),
                        _ => return Flow::Trap("internal: vec push type".to_owned()),
                    },
                    Some(Val::VecF(v)) => match val {
                        Val::Float(x) => v.push(x),
                        _ => return Flow::Trap("internal: f64vec push type".to_owned()),
                    },
                    Some(Val::VecS(v)) => match val {
                        Val::Str(s) => v.push(s),
                        _ => return Flow::Trap("internal: strvec push type".to_owned()),
                    },
                    Some(Val::VecG(v)) => v.push(val),
                    Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: gvec push on non-vec".to_owned()),
                }
            }
            Statement::StrVecPop(id, line, col) => {
                match locals.get_mut(id) {
                    Some(Val::VecS(v)) => {
                        if v.pop().is_none() { return trap("pop on empty vector", *line, *col); }
                    }
                    Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: pop on non-vec".to_owned()),
                }
            }
            Statement::GVecPop(id, elem_ty, line, col) => {
                let popped = match locals.get_mut(id) {
                    Some(Val::VecI(v)) => v.pop().map(Val::Int),
                    Some(Val::VecF(v)) => v.pop().map(Val::Float),
                    Some(Val::VecS(v)) => v.pop().map(Val::Str),
                    Some(Val::VecG(v)) => v.pop(),
                    Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: pop on non-vec".to_owned()),
                };
                let Some(popped) = popped else { return trap("pop on empty vector", *line, *col) };
                // The popped element releases exactly once, like the runtime's
                // `ae_gvec_pop` drop hook.
                if let Err(flow) = release_val(env, popped, *elem_ty) {
                    return flow;
                }
            }
            // P2.4: vector operations on a struct's vector field. The field
            // value is read out, mutated, and written back; a `&mut` root
            // resolves through the lender's frame.
            Statement::VecPushField(id, field, _, value_expr, elem_ty, _, line, col) => {
                let moving = is_owned_type(*elem_ty, &env.program.structs, &env.program.enums);
                let value = match eval_expr(env, value_expr, locals, caller_locals, moving) {
                    Ok(value) => value,
                    Err(flow) => return flow,
                };
                let Some(mut container) = field_place_get(locals, caller_locals, *id, field) else {
                    return Flow::Trap("internal: vector field write on a non-struct".to_owned());
                };
                match &mut container {
                    Val::VecI(v) => match value { Val::Int(n) => v.push(n), _ => return Flow::Trap("internal: vec push type".to_owned()) },
                    Val::VecF(v) => match value { Val::Float(x) => v.push(x), _ => return Flow::Trap("internal: f64vec push type".to_owned()) },
                    Val::VecS(v) => match value { Val::Str(s) => v.push(s), _ => return Flow::Trap("internal: strvec push type".to_owned()) },
                    Val::VecG(v) => v.push(value),
                    Val::Moved => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: push on non-vec".to_owned()),
                }
                if !field_place_put(locals, caller_locals, *id, field, container) {
                    return Flow::Trap("internal: vector field write lost its container".to_owned());
                }
            }
            Statement::VecPopField(id, field, _, elem_ty, line, col) => {
                let Some(mut container) = field_place_get(locals, caller_locals, *id, field) else {
                    return Flow::Trap("internal: vector field write on a non-struct".to_owned());
                };
                let popped = match &mut container {
                    Val::VecI(v) => v.pop().map(Val::Int),
                    Val::VecF(v) => v.pop().map(Val::Float),
                    Val::VecS(v) => v.pop().map(Val::Str),
                    Val::VecG(v) => v.pop(),
                    Val::Moved => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: pop on non-vec".to_owned()),
                };
                if !field_place_put(locals, caller_locals, *id, field, container) {
                    return Flow::Trap("internal: vector field write lost its container".to_owned());
                }
                let Some(popped) = popped else { return trap("pop on empty vector", *line, *col) };
                if let Err(flow) = release_val(env, popped, *elem_ty) {
                    return flow;
                }
            }
            Statement::VecStoreField(id, field, _, index_expr, value_expr, elem_ty, _, line, col) => {
                let index = match eval_expr(env, index_expr, locals, caller_locals, false) {
                    Ok(Val::Int(n)) => n,
                    Ok(_) => return Flow::Trap("internal: index not i64".to_owned()),
                    Err(f) => return f,
                };
                let Some(mut container) = field_place_get(locals, caller_locals, *id, field) else {
                    return Flow::Trap("internal: vector field write on a non-struct".to_owned());
                };
                // The index traps before the right side runs.
                let len = match &container {
                    Val::VecI(v) => v.len(),
                    Val::VecF(v) => v.len(),
                    Val::VecS(v) => v.len(),
                    Val::VecG(v) => v.len(),
                    Val::Moved => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: store on non-vec".to_owned()),
                };
                if index < 0 || (index as usize) >= len { return trap("array index out of bounds", *line, *col); }
                let moving = is_owned_type(*elem_ty, &env.program.structs, &env.program.enums);
                let value = match eval_expr(env, value_expr, locals, caller_locals, moving) {
                    Ok(value) => value,
                    Err(flow) => return flow,
                };
                let replaced = match &mut container {
                    Val::VecI(v) => {
                        if index < 0 || (index as usize) >= v.len() { return trap("array index out of bounds", *line, *col); }
                        match value {
                            Val::Int(n) => Val::Int(std::mem::replace(&mut v[index as usize], n)),
                            _ => return Flow::Trap("internal: vec store type".to_owned()),
                        }
                    }
                    Val::VecF(v) => {
                        if index < 0 || (index as usize) >= v.len() { return trap("array index out of bounds", *line, *col); }
                        match value {
                            Val::Float(x) => Val::Float(std::mem::replace(&mut v[index as usize], x)),
                            _ => return Flow::Trap("internal: f64vec store type".to_owned()),
                        }
                    }
                    Val::VecS(v) => {
                        if index < 0 || (index as usize) >= v.len() { return trap("array index out of bounds", *line, *col); }
                        match value {
                            Val::Str(s) => Val::Str(std::mem::replace(&mut v[index as usize], s)),
                            _ => return Flow::Trap("internal: strvec store type".to_owned()),
                        }
                    }
                    Val::VecG(v) => {
                        if index < 0 || (index as usize) >= v.len() { return trap("array index out of bounds", *line, *col); }
                        std::mem::replace(&mut v[index as usize], value)
                    }
                    Val::Moved => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: store on non-vec".to_owned()),
                };
                if !field_place_put(locals, caller_locals, *id, field, container) {
                    return Flow::Trap("internal: vector field write lost its container".to_owned());
                }
                if let Err(flow) = release_val(env, replaced, *elem_ty) {
                    return flow;
                }
            }
            Statement::VecSortField(id, field, _, elem_ty, reverse, line, col) => {
                let Some(mut container) = field_place_get(locals, caller_locals, *id, field) else {
                    return Flow::Trap("internal: vector field write on a non-struct".to_owned());
                };
                match &mut container {
                    Val::VecI(v) => if *reverse { v.reverse() } else { v.sort() },
                    Val::VecS(v) if *elem_ty == Type::String => if *reverse { v.reverse() } else { v.sort() },
                    Val::Moved => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: sort on non-vec".to_owned()),
                }
                if !field_place_put(locals, caller_locals, *id, field, container) {
                    return Flow::Trap("internal: vector field write lost its container".to_owned());
                }
            }
            // `m[key] = value;` (and the field form): the map owns the
            // bytes, the key copies, and the value must match the map's
            // value type — the same contract the runtime's put enforces.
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
            }
            Statement::MapPut(place, key_expr, value_expr, ..) => {
                let key = match eval_expr(env, key_expr, locals, caller_locals, false) {
                    Ok(Val::Str(k)) => k,
                    Ok(_) => return Flow::Trap("internal: map key type".to_owned()),
                    Err(f) => return f,
                };
                let int_value = match eval_expr(env, value_expr, locals, caller_locals, false) {
                    Ok(Val::Int(n)) => Some(n),
                    Ok(Val::Float(_)) | Ok(Val::Str(_)) => None,
                    Err(f) => return f,
                    _ => return Flow::Trap("internal: map value type".to_owned()),
                };
                let float_value = match eval_expr(env, value_expr, locals, caller_locals, false) {
                    Ok(Val::Float(x)) => Some(x),
                    _ => None,
                };
                let string_value = match eval_expr(env, value_expr, locals, caller_locals, false) {
                    Ok(Val::Str(s)) => Some(s),
                    _ => None,
                };
                match place {
                    MapPlace::Pointer(..) => return Flow::Trap("map put over a heap slot cannot run in the interpreter; run the compiled program".to_owned()),
                    MapPlace::Var(id, MapKind::Int) | MapPlace::VarBorrow(id, MapKind::Int) => match locals.get_mut(id) {
                        Some(Val::Map(m)) => { if let Some(n) = int_value { m.insert(key, n); } }
                        _ => return Flow::Trap("internal: map put on non-map".to_owned()),
                    },
                    MapPlace::Var(id, MapKind::Float) | MapPlace::VarBorrow(id, MapKind::Float) => match locals.get_mut(id) {
                        Some(Val::MapF(m)) => { if let Some(x) = float_value { m.insert(key, x); } }
                        _ => return Flow::Trap("internal: map put on non-map".to_owned()),
                    },
                    MapPlace::Var(id, MapKind::Str) | MapPlace::VarBorrow(id, MapKind::Str) => match locals.get_mut(id) {
                        Some(Val::MapS(m)) => { if let Some(s) = string_value { m.insert(key, s); } }
                        _ => return Flow::Trap("internal: map put on non-map".to_owned()),
                    },
                    MapPlace::Field(id, fname, MapKind::Int) | MapPlace::FieldPtr(id, fname, MapKind::Int) => match locals.get_mut(id) {
                        Some(Val::Struct(_, fields)) => match fields.get_mut(fname) {
                            Some(Val::Map(m)) => { if let Some(n) = int_value { m.insert(key, n); } }
                            _ => return Flow::Trap("internal: map put on non-map field".to_owned()),
                        },
                        _ => return Flow::Trap("internal: map put on non-struct".to_owned()),
                    },
                    MapPlace::Field(id, fname, MapKind::Float) | MapPlace::FieldPtr(id, fname, MapKind::Float) => match locals.get_mut(id) {
                        Some(Val::Struct(_, fields)) => match fields.get_mut(fname) {
                            Some(Val::MapF(m)) => { if let Some(x) = float_value { m.insert(key, x); } }
                            _ => return Flow::Trap("internal: map put on non-map field".to_owned()),
                        },
                        _ => return Flow::Trap("internal: map put on non-struct".to_owned()),
                    },
                    MapPlace::Field(id, fname, MapKind::Str) | MapPlace::FieldPtr(id, fname, MapKind::Str) => match locals.get_mut(id) {
                        Some(Val::Struct(_, fields)) => match fields.get_mut(fname) {
                            Some(Val::MapS(m)) => { if let Some(s) = string_value { m.insert(key, s); } }
                            _ => return Flow::Trap("internal: map put on non-map field".to_owned()),
                        },
                        _ => return Flow::Trap("internal: map put on non-struct".to_owned()),
                    },
                }
            }
            Statement::StrVecStore(id, idx_expr, val_expr, line, col, _) => {
                let idx = match eval_expr(env, idx_expr, locals, caller_locals, false) {
                    Ok(Val::Int(n)) => n,
                    Ok(_) => return Flow::Trap("internal: index not i64".to_owned()),
                    Err(f) => return f,
                };
                let val = match eval_expr(env, val_expr, locals, caller_locals, false) {
                    Ok(Val::Str(s)) => s,
                    Ok(_) => return Flow::Trap("internal: strvec store type".to_owned()),
                    Err(f) => return f,
                };
                match locals.get_mut(id) {
                    Some(Val::VecS(v)) => {
                        if idx < 0 || (idx as usize) >= v.len() { return trap("array index out of bounds", *line, *col); }
                        v[idx as usize] = val;
                    }
                    Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: strvec store on non-vec".to_owned()),
                }
            }
            Statement::SliceStore(id, idx_expr, val_expr, _elem_ty, line, col) => {
                // ADR-0236 rung 4: the write goes to the owner's slot in the
                // calling frame, through the mutable slice's window.
                let idx = match eval_expr(env, idx_expr, locals, caller_locals, false) {
                    Ok(Val::Int(n)) => n,
                    Ok(_) => return Flow::Trap("internal: slice store index type".to_owned()),
                    Err(f) => return f,
                };
                let (owner, start, len) = match read_var(locals, caller_locals, *id, *line, *col) {
                    Ok(Val::SliceMutRef { owner, start, len }) => (owner, start, len),
                    Ok(_) => return Flow::Trap("internal: slice store on a read-only slice".to_owned()),
                    Err(f) => return f,
                };
                if idx < 0 || idx >= len { return trap("array index out of bounds", *line, *col); }
                let abs = (start + idx) as usize;
                let val = match eval_expr(env, val_expr, locals, caller_locals, false) {
                    Ok(v) => v,
                    Err(f) => return f,
                };
                let Some(caller) = caller_locals.as_mut() else {
                    return Flow::Trap("internal: dangling mutable slice".to_owned());
                };
                match caller.get_mut(&owner) {
                    Some(Val::VecI(values)) => match val {
                        Val::Int(n) => values[abs] = n,
                        _ => return Flow::Trap("internal: slice store type".to_owned()),
                    },
                    Some(Val::VecF(values)) => match val {
                        Val::Float(x) => values[abs] = x,
                        _ => return Flow::Trap("internal: slice store type".to_owned()),
                    },
                    Some(Val::VecG(values)) => values[abs] = val,
                    Some(Val::Array(values)) => values[abs] = val,
                    Some(Val::Moved) => return trap("use of moved value", *line, *col),
                    _ => return Flow::Trap("internal: slice store on non-vector owner".to_owned()),
                }
            }
            Statement::GVecStore(id, idx_expr, val_expr, elem_ty, line, col) => {
                let idx = match eval_expr(env, idx_expr, locals, caller_locals, false) {
                    Ok(Val::Int(n)) => n,
                    Ok(_) => return Flow::Trap("internal: index not i64".to_owned()),
                    Err(f) => return f,
                };
                // The index traps before the right side runs, like the
                // compiled store.
                let len = match locals.get(id) {
                    Some(Val::VecI(v)) => v.len(),
                    Some(Val::VecF(v)) => v.len(),
                    Some(Val::VecS(v)) => v.len(),
                    Some(Val::VecG(v)) => v.len(),
                    Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: store on non-vec".to_owned()),
                };
                if idx < 0 || (idx as usize) >= len { return trap("array index out of bounds", *line, *col); }
                let moving = is_owned_type(*elem_ty, &env.program.structs, &env.program.enums);
                let val = match eval_expr(env, val_expr, locals, caller_locals, moving) {
                    Ok(v) => v,
                    Err(f) => return f,
                };
                let replaced = match locals.get_mut(id) {
                    Some(Val::VecI(v)) => {
                        if idx < 0 || (idx as usize) >= v.len() { return trap("array index out of bounds", *line, *col); }
                        match val {
                            Val::Int(n) => Some(Val::Int(std::mem::replace(&mut v[idx as usize], n))),
                            _ => return Flow::Trap("internal: vec store type".to_owned()),
                        }
                    }
                    Some(Val::VecF(v)) => {
                        if idx < 0 || (idx as usize) >= v.len() { return trap("array index out of bounds", *line, *col); }
                        match val {
                            Val::Float(x) => Some(Val::Float(std::mem::replace(&mut v[idx as usize], x))),
                            _ => return Flow::Trap("internal: f64vec store type".to_owned()),
                        }
                    }
                    Some(Val::VecS(v)) => {
                        if idx < 0 || (idx as usize) >= v.len() { return trap("array index out of bounds", *line, *col); }
                        match val {
                            Val::Str(s) => Some(Val::Str(std::mem::replace(&mut v[idx as usize], s))),
                            _ => return Flow::Trap("internal: strvec store type".to_owned()),
                        }
                    }
                    Some(Val::VecG(v)) => {
                        if idx < 0 || (idx as usize) >= v.len() { return trap("array index out of bounds", *line, *col); }
                        let old = std::mem::replace(&mut v[idx as usize], val);
                        Some(old)
                    }
                    Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: gvec store on non-vec".to_owned()),
                };
                // The overwritten element releases exactly once, like the
                // runtime's `ae_gvec_set` drop hook.
                if let Some(old) = replaced
                    && let Err(flow) = release_val(env, old, *elem_ty)
                {
                    return flow;
                }
            }
            Statement::Sort(id, is_str, line, col) => {
                match locals.get_mut(id) {
                    Some(Val::VecI(v)) if !*is_str => v.sort(),
                    Some(Val::VecS(v)) if *is_str => v.sort(),
                    Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: sort target".to_owned()),
                }
            }
            Statement::Reverse(id, is_str, line, col) => {
                match locals.get_mut(id) {
                    Some(Val::VecI(v)) if !*is_str => v.reverse(),
                    Some(Val::VecS(v)) if *is_str => v.reverse(),
                    Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: reverse target".to_owned()),
                }
            }
            // `swap(v, i, j)`: both indices are bounds-checked before either
            // slot changes, so a failed call leaves the vector untouched.
            Statement::VecSwap(id, _, first, second, line, col) => {
                let first = match eval_expr(env, first, locals, caller_locals, false) {
                    Ok(Val::Int(n)) => n,
                    Ok(_) => return Flow::Trap("internal: swap index type".to_owned()),
                    Err(f) => return f,
                };
                let second = match eval_expr(env, second, locals, caller_locals, false) {
                    Ok(Val::Int(n)) => n,
                    Ok(_) => return Flow::Trap("internal: swap index type".to_owned()),
                    Err(f) => return f,
                };
                let in_bounds = |len: usize| first >= 0 && second >= 0 && (first as usize) < len && (second as usize) < len;
                match locals.get_mut(id) {
                    Some(Val::VecI(v)) => {
                        if !in_bounds(v.len()) { return trap("array index out of bounds", *line, *col); }
                        v.swap(first as usize, second as usize);
                    }
                    Some(Val::VecS(v)) => {
                        if !in_bounds(v.len()) { return trap("array index out of bounds", *line, *col); }
                        v.swap(first as usize, second as usize);
                    }
                    Some(Val::VecF(v)) => {
                        if !in_bounds(v.len()) { return trap("array index out of bounds", *line, *col); }
                        v.swap(first as usize, second as usize);
                    }
                    Some(Val::VecG(v)) => {
                        if !in_bounds(v.len()) { return trap("array index out of bounds", *line, *col); }
                        v.swap(first as usize, second as usize);
                    }
                    Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: swap target".to_owned()),
                }
            }
            // `insert(v, i, x)`: the open slot accepts index 0..=len; a
            // string element copies in, an owned element moves in.
            Statement::VecInsert(id, index_expr, value_expr, elem_ty, line, col) => {
                let index = match eval_expr(env, index_expr, locals, caller_locals, false) {
                    Ok(Val::Int(n)) => n,
                    Ok(_) => return Flow::Trap("internal: insert index type".to_owned()),
                    Err(f) => return f,
                };
                let string_elem = *elem_ty == Type::String;
                let moving = !string_elem && is_owned_type(*elem_ty, &env.program.structs, &env.program.enums);
                let value = match eval_expr(env, value_expr, locals, caller_locals, moving) {
                    Ok(v) => v,
                    Err(f) => return f,
                };
                let in_bounds = |len: usize| index >= 0 && (index as usize) <= len;
                match locals.get_mut(id) {
                    Some(Val::VecI(v)) => match value {
                        Val::Int(n) => {
                            if !in_bounds(v.len()) { return trap("vector insert index out of bounds", *line, *col); }
                            v.insert(index as usize, n);
                        }
                        _ => return Flow::Trap("internal: vec insert type".to_owned()),
                    },
                    Some(Val::VecS(v)) => match value {
                        Val::Str(s) => {
                            if !in_bounds(v.len()) { return trap("vector insert index out of bounds", *line, *col); }
                            v.insert(index as usize, s);
                        }
                        _ => return Flow::Trap("internal: vec insert type".to_owned()),
                    },
                    Some(Val::VecF(v)) => match value {
                        Val::Float(x) => {
                            if !in_bounds(v.len()) { return trap("vector insert index out of bounds", *line, *col); }
                            v.insert(index as usize, x);
                        }
                        _ => return Flow::Trap("internal: vec insert type".to_owned()),
                    },
                    Some(Val::VecG(v)) => {
                        if !in_bounds(v.len()) { return trap("vector insert index out of bounds", *line, *col); }
                        v.insert(index as usize, value);
                    }
                    Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: insert target".to_owned()),
                }
            }
            // `remove_at(v, i)`: drop the element and close the hole.
            Statement::VecRemoveAt(id, index_expr, elem_ty, line, col) => {
                let index = match eval_expr(env, index_expr, locals, caller_locals, false) {
                    Ok(Val::Int(n)) => n,
                    Ok(_) => return Flow::Trap("internal: remove_at index type".to_owned()),
                    Err(f) => return f,
                };
                let in_bounds = |len: usize| index >= 0 && (index as usize) < len;
                match locals.get_mut(id) {
                    Some(Val::VecI(v)) => {
                        if !in_bounds(v.len()) { return trap("array index out of bounds", *line, *col); }
                        v.remove(index as usize);
                    }
                    Some(Val::VecS(v)) => {
                        if !in_bounds(v.len()) { return trap("array index out of bounds", *line, *col); }
                        v.remove(index as usize);
                    }
                    Some(Val::VecF(v)) => {
                        if !in_bounds(v.len()) { return trap("array index out of bounds", *line, *col); }
                        v.remove(index as usize);
                    }
                    Some(Val::VecG(v)) => {
                        if !in_bounds(v.len()) { return trap("array index out of bounds", *line, *col); }
                        let removed = v.remove(index as usize);
                        // The removed element releases exactly once, like the
                        // runtime's `ae_gvec_remove_at` drop hook: a user
                        // `Drop` runs before the hole closes.
                        if let Err(flow) = release_val(env, removed, *elem_ty) {
                            return flow;
                        }
                    }
                    Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                    _ => return Flow::Trap("internal: remove_at target".to_owned()),
                }
            }
            Statement::Print(printed) => {
                match printed {
                    Printed::Text(t) => {
                        env.out.push_str(&unescape_str(t));
                        env.out.push('\n');
                    }
                    Printed::Expr(e) => {
                        match eval_expr(env, e, locals, caller_locals, false) {
                            Ok(v) => {
                                env.out.push_str(&format_val(&v));
                                env.out.push('\n');
                            }
                            Err(f) => return f,
                        }
                    }
                }
            }
            Statement::Assert(cond, line, col) => {
                match eval_expr(env, cond, locals, caller_locals, false) {
                    Ok(Val::Bool(true)) => {}
                    Ok(Val::Bool(false)) => return trap("assertion failed", *line, *col),
                    Ok(_) => return Flow::Trap("internal: assert non-bool".to_owned()),
                    Err(f) => return f,
                }
            }
            Statement::If(cond, yes, no) => {
                let b = match eval_expr(env, cond, locals, caller_locals, false) {
                    Ok(Val::Bool(b)) => b,
                    Ok(_) => return Flow::Trap("internal: if condition non-bool".to_owned()),
                    Err(f) => return f,
                };
                let flow = if b {
                    eval_stmts(env, yes, locals, caller_locals)
                } else {
                    eval_stmts(env, no, locals, caller_locals)
                };
                if !matches!(flow, Flow::Next) {
                    return flow;
                }
            }
            Statement::While(cond, body) => {
                loop {
                    let b = match eval_expr(env, cond, locals, caller_locals, false) {
                        Ok(Val::Bool(b)) => b,
                        Ok(_) => return Flow::Trap("internal: while condition non-bool".to_owned()),
                        Err(f) => return f,
                    };
                    if !b { break; }
                    match eval_stmts(env, body, locals, caller_locals) {
                        Flow::Next | Flow::Continue(0) => continue,
                        Flow::Continue(d) => return Flow::Continue(d - 1),
                        Flow::Break => break,
                        other => return other,
                    }
                }
            }
            Statement::For(var, end_var, body, _label, line, col) => {
                // The tree's counted loop: `counter` and `limit` are i64 slots
                // the parser declared before the loop, and a vec loop's
                // element binding sits at the top of the body, reading the
                // counter — so re-reading both slots each iteration is the
                // whole semantics. The hidden increment is the checked add at
                // the loop's position, exactly what the C backend emits.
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
                    if counter >= limit { break; }
                    match eval_stmts(env, body, locals, caller_locals) {
                        Flow::Next | Flow::Continue(0) => {}
                        Flow::Continue(d) => return Flow::Continue(d - 1),
                        Flow::Break => break,
                        other => return other,
                    }
                    match counter.checked_add(1) {
                        Some(n) => { locals.insert(*var, Val::Int(n)); }
                        None => return trap("integer overflow", *line, *col),
                    }
                }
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
                        let flow = eval_stmts(env, &arm.body, locals, caller_locals);
                        if !matches!(flow, Flow::Next) {
                            return flow;
                        }
                        break;
                    }
                }
            }
            Statement::Return(expr, frees) => {
                let res = match eval_expr(env, expr, locals, caller_locals, true) {
                    Ok(v) => v,
                    Err(f) => return f,
                };
                if let Err(f) = release_frees(env, locals, frees) { return f; }
                return Flow::Return(res);
            }
            Statement::ReturnField { value: expr, field_move, frees } => {
                // ADR-0250: copy the moved field into the return value, then
                // mark only that leaf Moved so the source's release frees the
                // remaining fields exactly once.
                let res = match eval_expr(env, expr, locals, caller_locals, true) {
                    Ok(v) => v,
                    Err(f) => return f,
                };
                let updated = field_place_put(locals, caller_locals, field_move.source, &field_move.path, Val::Moved);
                if !updated { locals.insert(field_move.source, Val::Moved); }
                if let Err(f) = release_frees(env, locals, frees) { return f; }
                return Flow::Return(res);
            }
            Statement::Exit(expr, frees) => {
                let code = match eval_expr(env, expr, locals, caller_locals, false) {
                    Ok(Val::Int(code)) => (code & 0xFF) as u8,
                    Ok(_) => 1,
                    Err(f) => return f,
                };
                if let Err(f) = release_frees(env, locals, frees) { return f; }
                return Flow::Exit(code);
            }
            // `?`: the success variant binds its payload and continues; the
            // failure variant propagates out of the function unchanged.
            Statement::Propagate(expr, _, _, binding, frees) => {
                let value = match eval_expr(env, expr, locals, caller_locals, false) {
                Ok(v) => v,
                Err(f) => return f,
            };
                match value {
                    Val::Enum(eid, vidx, payloads) if vidx != 0 => {
                        if let Err(f) = release_frees(env, locals, frees) { return f; }
                        return Flow::Return(Val::Enum(eid, vidx, payloads));
                    }
                    Val::Enum(_, _, payloads) => {
                        if let (Some((id, _)), Some(payload)) = (binding, payloads.first()) {
                            locals.insert(*id, payload.clone());
                        }
                    }
                    _ => return Flow::Trap("internal: propagate subject".to_owned()),
                }
            }
            Statement::Break => return Flow::Break,
            // A `continue` targets the innermost enclosing loop — the
            // statement's label is the C backend's naming bookkeeping, not a
            // targeting depth. The Flow::Continue(0) is what every loop arm
            // (for, while, for-tokens) catches as its own step.
            Statement::Continue(_) => return Flow::Continue(0),
            Statement::Frees(frees) => {
                if let Err(f) = release_frees(env, locals, frees) { return f; }
            }
            // An `unsafe` block is a scoping container (M2.12 slice 1): the
            // inner statements evaluate inline and any control flow — a
            // return, a break, a continue — unwinds through it unchanged.
            Statement::Unsafe(inner) => {
                let flow = eval_stmts(env, inner, locals, caller_locals);
                if !matches!(flow, Flow::Next) { return flow; }
            }
            // `*p = value;` (M2.12 slice 3): the pointer variable evaluates to
            // the slot it names; the write replaces that slot's current value,
            // exactly what the compiled backends' `*ptr = value` does.
            // spec/concurrency.md §8: the store writes the shared cell.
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
            Statement::TaskSpawn(ex, slots, _callable, cid, ..) | Statement::ScopeSpawn(ex, slots, _callable, cid, ..) | Statement::PoolSpawn(ex, slots, _callable, cid, ..) => {
                let eid = match eval_expr(env, ex, locals, caller_locals, false) {
                    Ok(Val::Exec(id)) | Ok(Val::TaskScope(id)) | Ok(Val::Pool(id)) => id,
                    Ok(_) => return Flow::Trap("internal: task/scope/pool spawn on a non-handle".to_owned()),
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
                let pointer = match eval_expr(env, &Expr::Variable(*id, Type::Int(IntTy::I64), 0, 0), locals, caller_locals, false) {
                    Ok(val) => val,
                    Err(flow) => return flow,
                };
                let target = match pointer {
                    Val::Ptr(slot) => slot,
                    _ => return Flow::Trap("internal: pointer write through a non-pointer".to_owned()),
                };
                let written = match eval_expr(env, value, locals, caller_locals, false) {
                    Ok(val) => val,
                    Err(flow) => return flow,
                };
                locals.insert(target, written);
            }
            _ => return Flow::Trap("unsupported statement in MIR interpreter".to_owned()),
        }
    }
    Flow::Next
}

pub(super) fn read_var(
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
                && let Some(v) = caller.get(target_id) {
                    return Ok(v.clone());
                }
            Err(Flow::Trap("internal: dangling reference in interpreter".to_owned()))
        }
        Some(v) => Ok(v.clone()),
        None => Err(Flow::Trap(format!("internal: uninitialized local v{id}"))),
    }
}

pub(super) fn invoke_fn_val(
    env: &mut Env<'_>,
    val: Val,
    args: &[Argument],
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Result<Val, Flow> {
    let target_fn = match val {
        Val::FnPtr(fid) => fid,
        Val::Closure(cid) => env.program.ctx.closure_fn_id(cid),
        _ => return Err(Flow::Trap("internal: indirect call on non-function".to_owned())),
    };
    invoke_call(env, target_fn, args, locals, caller_locals)
}

pub(super) fn invoke_call(
    env: &mut Env<'_>,
    fn_id: usize,
    args: &[Argument],
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Result<Val, Flow> {
    // Bit-preserving float transport used by Chan[f64] (B7) is a pure
    // primitive with no foreign body; the interpreter supplies it directly
    // instead of rejecting the extern.
    if let Some(name) = env.program.ctx.extern_name(fn_id)
        && let Some(Argument::Value(expression)) = args.first()
    {
        match name.as_str() {
            "ae_f64_bits" => {
                if let Val::Float(value) = eval_expr(env, expression, locals, caller_locals, true)? {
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
    let callee = *env.fns.get(&fn_id).ok_or_else(|| {
        match env.program.ctx.extern_name(fn_id) {
            // A declared extern has no ae body to interpret (M2.12
            // slice 4): the compiled backends link the C symbol; the
            // interpreter cannot.
            Some(name) => Flow::Trap(format!("extern '{name}' cannot run in the interpreter; run the compiled program")),
            None => Flow::Trap(format!("internal: missing fn #{fn_id}")),
        }
    })?;
    let mut callee_locals: HashMap<usize, Val> = HashMap::new();
    // A &mut parameter whose slot already holds a reference (a &mut borrow
    // forwarded deeper) resolves to a copy-in: the callee mutates its own
    // copy and the value is written back to the original frame on return.
    // The direct case keeps the live reference, whose one-level target the
    // callee's caller frame reaches.
    let mut copy_backs: Vec<(usize, usize)> = Vec::new();
    // Borrowed maps and vectors are copied into the callee's frame (the struct
    // case resolves places through the caller instead), so their mutations have
    // to travel back to the slot that handed them in.
    let mut slot_copy_backs: Vec<(usize, usize)> = Vec::new();
    for ((param_id, param_ty), arg) in callee.params.iter().zip(args.iter()) {
        let val = match arg {
            // A `&mut [T]` parameter receives the owner's slot plus the
            // window, not a snapshot: the callee's reads and (rung 4b)
            // stores go through the calling frame (ADR-0236 rung 4).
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
                    Expr::SliceOf(slot, Type::Vector(_), ..) => {
                        Val::SliceMutRef { owner: *slot, start: 0, len: owner_len(locals, slot)? }
                    }
                    // `&mut v[start..end]` (ADR-0236 rung 4): the bounds run in
                    // the caller's frame; the window keeps the owner's slot.
                    Expr::SliceRange(slot, Type::Vector(_), _, start_expr, end_expr, line, col) => {
                        let start = match eval_expr(env, start_expr, locals, caller_locals, false)? {
                            Val::Int(n) => n,
                            _ => return Err(Flow::Trap("internal: slice range bound type".to_owned())),
                        };
                        let end = match eval_expr(env, end_expr, locals, caller_locals, false)? {
                            Val::Int(n) => n,
                            _ => return Err(Flow::Trap("internal: slice range bound type".to_owned())),
                        };
                        let len = owner_len(locals, slot)?;
                        if start < 0 || end < start || end > len {
                            return Err(trap("slice range out of bounds", *line, *col));
                        }
                        Val::SliceMutRef { owner: *slot, start, len: end - start }
                    }
                    _ => eval_expr(env, e, locals, caller_locals, true)?,
                }
            }
            Argument::Value(e) => eval_expr(env, e, locals, caller_locals, true)?,
            Argument::View(e) => eval_expr(env, e, locals, caller_locals, false)?,
            Argument::Borrow(slot, _) => {
                if matches!(param_ty, Type::StructMut(_)) {
                    if let Some(Val::Ref(target)) = locals.get(slot).cloned() {
                        // The reference's target lives in the frame that
                        // handed the borrow down: the caller's own locals,
                        // or — for a chain — the caller's caller's.
                        // The reference's target names a slot in the frame
                        // that created it — from this call's perspective, the
                        // caller_locals.
                        let value = caller_locals.as_ref()
                            .and_then(|caller| caller.get(&target).cloned())
                            .ok_or_else(|| Flow::Trap("internal: dangling reference in interpreter".to_owned()))?;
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
    // The copy-ins write back to the frames their references named.
    for (param_id, target) in &copy_backs {
        if let Some(value) = callee_locals.get(param_id)
            && let Some(caller) = caller_locals.as_mut() {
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

pub(super) fn drain_exec_queue(env: &mut Env, eid: usize) -> Result<i64, Flow> {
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
                                let b = match eval_expr(env, cond, &mut task.locals, &mut None, false) {
                                    Ok(Val::Bool(b)) => b,
                                    Ok(_) => return Err(Flow::Trap("internal: non-bool if condition".to_owned())),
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
                                match eval_stmts(env, std::slice::from_ref(other), &mut task.locals, &mut None) {
                                    Flow::Next => {}
                                    Flow::Return(_) => { task.stack.clear(); break; }
                                    Flow::Break => {
                                        while let Some(f) = task.stack.pop() {
                                            if matches!(f, TaskFrame::While(..)) { break; }
                                        }
                                        break;
                                    }
                                    Flow::Continue(_) => { break; }
                                    Flow::Exit(c) => return Err(Flow::Exit(c)),
                                    Flow::Trap(m) => return Err(Flow::Trap(m)),
                                }
                            }
                        }
                    }
                    if yielded { break; }
                }
                TaskFrame::While(cond, body) => {
                    let b = match eval_expr(env, &cond, &mut task.locals, &mut None, false) {
                        Ok(Val::Bool(b)) => b,
                        Ok(_) => return Err(Flow::Trap("internal: non-bool while condition".to_owned())),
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
