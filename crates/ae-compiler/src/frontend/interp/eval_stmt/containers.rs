//! Container (array, vector, slice, and map) statement evaluation.

use std::collections::HashMap;

use super::super::*;

pub(super) fn eval_container_stmt(
    env: &mut Env<'_>,
    stmt: &Statement,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Flow {
    match stmt {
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
        Statement::StrVecPop(id, line, col) => match locals.get_mut(id) {
            Some(Val::VecS(v)) => {
                if v.pop().is_none() {
                    return trap("pop on empty vector", *line, *col);
                }
            }
            Some(Val::Moved) => return trap("use of moved vector", *line, *col),
            _ => return Flow::Trap("internal: pop on non-vec".to_owned()),
        },
        Statement::GVecPop(id, elem_ty, line, col) => {
            let popped = match locals.get_mut(id) {
                Some(Val::VecI(v)) => v.pop().map(Val::Int),
                Some(Val::VecF(v)) => v.pop().map(Val::Float),
                Some(Val::VecS(v)) => v.pop().map(Val::Str),
                Some(Val::VecG(v)) => v.pop(),
                Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                _ => return Flow::Trap("internal: pop on non-vec".to_owned()),
            };
            let Some(popped) = popped else {
                return trap("pop on empty vector", *line, *col);
            };
            if let Err(flow) = release_val(env, popped, *elem_ty) {
                return flow;
            }
        }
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
                Val::VecI(v) => match value {
                    Val::Int(n) => v.push(n),
                    _ => return Flow::Trap("internal: vec push type".to_owned()),
                },
                Val::VecF(v) => match value {
                    Val::Float(x) => v.push(x),
                    _ => return Flow::Trap("internal: f64vec push type".to_owned()),
                },
                Val::VecS(v) => match value {
                    Val::Str(s) => v.push(s),
                    _ => return Flow::Trap("internal: strvec push type".to_owned()),
                },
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
            let Some(popped) = popped else {
                return trap("pop on empty vector", *line, *col);
            };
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
            let len = match &container {
                Val::VecI(v) => v.len(),
                Val::VecF(v) => v.len(),
                Val::VecS(v) => v.len(),
                Val::VecG(v) => v.len(),
                Val::Moved => return trap("use of moved vector", *line, *col),
                _ => return Flow::Trap("internal: store on non-vec".to_owned()),
            };
            if index < 0 || (index as usize) >= len {
                return trap("array index out of bounds", *line, *col);
            }
            let moving = is_owned_type(*elem_ty, &env.program.structs, &env.program.enums);
            let value = match eval_expr(env, value_expr, locals, caller_locals, moving) {
                Ok(value) => value,
                Err(flow) => return flow,
            };
            let replaced = match &mut container {
                Val::VecI(v) => match value {
                    Val::Int(n) => Val::Int(std::mem::replace(&mut v[index as usize], n)),
                    _ => return Flow::Trap("internal: vec store type".to_owned()),
                },
                Val::VecF(v) => match value {
                    Val::Float(x) => Val::Float(std::mem::replace(&mut v[index as usize], x)),
                    _ => return Flow::Trap("internal: f64vec store type".to_owned()),
                },
                Val::VecS(v) => match value {
                    Val::Str(s) => Val::Str(std::mem::replace(&mut v[index as usize], s)),
                    _ => return Flow::Trap("internal: strvec store type".to_owned()),
                },
                Val::VecG(v) => std::mem::replace(&mut v[index as usize], value),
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
                Val::VecI(v) => {
                    if *reverse {
                        v.reverse()
                    } else {
                        v.sort()
                    }
                }
                Val::VecS(v) if *elem_ty == Type::String => {
                    if *reverse {
                        v.reverse()
                    } else {
                        v.sort()
                    }
                }
                Val::Moved => return trap("use of moved vector", *line, *col),
                _ => return Flow::Trap("internal: sort on non-vec".to_owned()),
            }
            if !field_place_put(locals, caller_locals, *id, field, container) {
                return Flow::Trap("internal: vector field write lost its container".to_owned());
            }
        }
        Statement::MapPut(place, key_expr, value_expr, ..) => {
            return eval_map_put(env, place, key_expr, value_expr, locals, caller_locals);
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
                    if idx < 0 || (idx as usize) >= v.len() {
                        return trap("array index out of bounds", *line, *col);
                    }
                    v[idx as usize] = val;
                }
                Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                _ => return Flow::Trap("internal: strvec store on non-vec".to_owned()),
            }
        }
        Statement::SliceStore(id, idx_expr, val_expr, _, line, col) => {
            return eval_slice_store(env, *id, idx_expr, val_expr, *line, *col, locals, caller_locals);
        }
        Statement::GVecStore(id, idx_expr, val_expr, elem_ty, line, col) => {
            return eval_gvec_store(
                env,
                *id,
                idx_expr,
                val_expr,
                *elem_ty,
                *line,
                *col,
                locals,
                caller_locals,
            );
        }
        Statement::Sort(id, is_str, line, col) => match locals.get_mut(id) {
            Some(Val::VecI(v)) if !*is_str => v.sort(),
            Some(Val::VecS(v)) if *is_str => v.sort(),
            Some(Val::Moved) => return trap("use of moved vector", *line, *col),
            _ => return Flow::Trap("internal: sort target".to_owned()),
        },
        Statement::Reverse(id, is_str, line, col) => match locals.get_mut(id) {
            Some(Val::VecI(v)) if !*is_str => v.reverse(),
            Some(Val::VecS(v)) if *is_str => v.reverse(),
            Some(Val::Moved) => return trap("use of moved vector", *line, *col),
            _ => return Flow::Trap("internal: reverse target".to_owned()),
        },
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
            let in_bounds = |len: usize| {
                first >= 0 && second >= 0 && (first as usize) < len && (second as usize) < len
            };
            match locals.get_mut(id) {
                Some(Val::VecI(v)) => {
                    if !in_bounds(v.len()) {
                        return trap("array index out of bounds", *line, *col);
                    }
                    v.swap(first as usize, second as usize);
                }
                Some(Val::VecS(v)) => {
                    if !in_bounds(v.len()) {
                        return trap("array index out of bounds", *line, *col);
                    }
                    v.swap(first as usize, second as usize);
                }
                Some(Val::VecF(v)) => {
                    if !in_bounds(v.len()) {
                        return trap("array index out of bounds", *line, *col);
                    }
                    v.swap(first as usize, second as usize);
                }
                Some(Val::VecG(v)) => {
                    if !in_bounds(v.len()) {
                        return trap("array index out of bounds", *line, *col);
                    }
                    v.swap(first as usize, second as usize);
                }
                Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                _ => return Flow::Trap("internal: swap target".to_owned()),
            }
        }
        Statement::VecInsert(id, index_expr, value_expr, elem_ty, line, col) => {
            return eval_vec_insert(
                env,
                *id,
                index_expr,
                value_expr,
                *elem_ty,
                *line,
                *col,
                locals,
                caller_locals,
            );
        }
        Statement::VecRemoveAt(id, index_expr, elem_ty, line, col) => {
            let index = match eval_expr(env, index_expr, locals, caller_locals, false) {
                Ok(Val::Int(n)) => n,
                Ok(_) => return Flow::Trap("internal: remove_at index type".to_owned()),
                Err(f) => return f,
            };
            let in_bounds = |len: usize| index >= 0 && (index as usize) < len;
            match locals.get_mut(id) {
                Some(Val::VecI(v)) => {
                    if !in_bounds(v.len()) {
                        return trap("array index out of bounds", *line, *col);
                    }
                    v.remove(index as usize);
                }
                Some(Val::VecS(v)) => {
                    if !in_bounds(v.len()) {
                        return trap("array index out of bounds", *line, *col);
                    }
                    v.remove(index as usize);
                }
                Some(Val::VecF(v)) => {
                    if !in_bounds(v.len()) {
                        return trap("array index out of bounds", *line, *col);
                    }
                    v.remove(index as usize);
                }
                Some(Val::VecG(v)) => {
                    if !in_bounds(v.len()) {
                        return trap("array index out of bounds", *line, *col);
                    }
                    let removed = v.remove(index as usize);
                    if let Err(flow) = release_val(env, removed, *elem_ty) {
                        return flow;
                    }
                }
                Some(Val::Moved) => return trap("use of moved vector", *line, *col),
                _ => return Flow::Trap("internal: remove_at target".to_owned()),
            }
        }
        _ => return Flow::Trap("internal: unexpected container statement".to_owned()),
    }
    Flow::Next
}

pub(super) fn eval_declare_from_element(
    env: &mut Env<'_>,
    id: usize,
    element_move: &ElementMove,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Flow {
    let ElementMove {
        source,
        index,
        line,
        column,
        ..
    } = element_move;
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
    locals.insert(id, moved);
    Flow::Next
}

pub(super) fn eval_field_store(
    env: &mut Env<'_>,
    id: usize,
    path: &[(String, Type)],
    val_expr: &Expr,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Flow {
    let val = match eval_expr(env, val_expr, locals, caller_locals, true) {
        Ok(v) => v,
        Err(f) => return f,
    };
    let ref_target = match locals.get(&id).cloned() {
        Some(Val::Ref(target_id)) => Some(target_id),
        _ => None,
    };
    let mut wrote = false;
    if let Some(target_id) = ref_target
        && let Some(caller) = caller_locals.as_mut()
        && let Some(Val::Struct(_, fields)) = caller.get_mut(&target_id)
    {
        wrote = insert_field_path(fields, path, val.clone());
    }
    if !wrote && let Some(Val::Struct(_, fields)) = locals.get_mut(&id) {
        insert_field_path(fields, path, val);
    }
    Flow::Next
}

fn eval_map_put(
    env: &mut Env<'_>,
    place: &MapPlace,
    key_expr: &Expr,
    value_expr: &Expr,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Flow {
    let key = match eval_expr(env, key_expr, locals, caller_locals, false) {
        Ok(Val::Str(k)) => k,
        Ok(Val::Int(n)) => n.to_string(),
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
        MapPlace::Pointer(..) => {
            return Flow::Trap(
                "map put over a heap slot cannot run in the interpreter; run the compiled program"
                    .to_owned(),
            )
        }
        MapPlace::Var(id, MapKind::Int) | MapPlace::VarBorrow(id, MapKind::Int) => {
            match locals.get_mut(id) {
                Some(Val::Map(m)) => {
                    if let Some(n) = int_value {
                        m.insert(key, n);
                    }
                }
                _ => return Flow::Trap("internal: map put on non-map".to_owned()),
            }
        }
        MapPlace::Var(id, MapKind::Float) | MapPlace::VarBorrow(id, MapKind::Float) => {
            match locals.get_mut(id) {
                Some(Val::MapF(m)) => {
                    if let Some(x) = float_value {
                        m.insert(key, x);
                    }
                }
                _ => return Flow::Trap("internal: map put on non-map".to_owned()),
            }
        }
        MapPlace::Var(id, MapKind::Str) | MapPlace::VarBorrow(id, MapKind::Str) => {
            match locals.get_mut(id) {
                Some(Val::MapS(m)) => {
                    if let Some(s) = string_value {
                        m.insert(key, s);
                    }
                }
                _ => return Flow::Trap("internal: map put on non-map".to_owned()),
            }
        }
        MapPlace::Var(id, MapKind::IInt) | MapPlace::VarBorrow(id, MapKind::IInt) => {
            match locals.get_mut(id) {
                Some(Val::IMap(m)) => {
                    if let Some(n) = int_value {
                        m.insert(key, n);
                    }
                }
                _ => return Flow::Trap("internal: map put on non-map".to_owned()),
            }
        }
        MapPlace::Var(id, MapKind::IStr) | MapPlace::VarBorrow(id, MapKind::IStr) => {
            match locals.get_mut(id) {
                Some(Val::IMapS(m)) => {
                    if let Some(s) = string_value {
                        m.insert(key, s);
                    }
                }
                _ => return Flow::Trap("internal: map put on non-map".to_owned()),
            }
        }
        MapPlace::Field(id, fname, MapKind::Int) | MapPlace::FieldPtr(id, fname, MapKind::Int) => {
            match locals.get_mut(id) {
                Some(Val::Struct(_, fields)) => match fields.get_mut(fname) {
                    Some(Val::Map(m)) => {
                        if let Some(n) = int_value {
                            m.insert(key, n);
                        }
                    }
                    _ => return Flow::Trap("internal: map put on non-map field".to_owned()),
                },
                _ => return Flow::Trap("internal: map put on non-struct".to_owned()),
            }
        }
        MapPlace::Field(id, fname, MapKind::Float)
        | MapPlace::FieldPtr(id, fname, MapKind::Float) => match locals.get_mut(id) {
            Some(Val::Struct(_, fields)) => match fields.get_mut(fname) {
                Some(Val::MapF(m)) => {
                    if let Some(x) = float_value {
                        m.insert(key, x);
                    }
                }
                _ => return Flow::Trap("internal: map put on non-map field".to_owned()),
            },
            _ => return Flow::Trap("internal: map put on non-struct".to_owned()),
        },
        MapPlace::Field(id, fname, MapKind::Str) | MapPlace::FieldPtr(id, fname, MapKind::Str) => {
            match locals.get_mut(id) {
                Some(Val::Struct(_, fields)) => match fields.get_mut(fname) {
                    Some(Val::MapS(m)) => {
                        if let Some(s) = string_value {
                            m.insert(key, s);
                        }
                    }
                    _ => return Flow::Trap("internal: map put on non-map field".to_owned()),
                },
                _ => return Flow::Trap("internal: map put on non-struct".to_owned()),
            }
        }
        MapPlace::Field(id, fname, MapKind::IInt)
        | MapPlace::FieldPtr(id, fname, MapKind::IInt) => {
            match locals.get_mut(id) {
                Some(Val::Struct(_, fields)) => match fields.get_mut(fname) {
                    Some(Val::IMap(m)) => {
                        if let Some(n) = int_value {
                            m.insert(key, n);
                        }
                    }
                    _ => return Flow::Trap("internal: map put on non-map field".to_owned()),
                },
                _ => return Flow::Trap("internal: map put on non-struct".to_owned()),
            }
        }
        MapPlace::Field(id, fname, MapKind::IStr)
        | MapPlace::FieldPtr(id, fname, MapKind::IStr) => {
            match locals.get_mut(id) {
                Some(Val::Struct(_, fields)) => match fields.get_mut(fname) {
                    Some(Val::IMapS(m)) => {
                        if let Some(s) = string_value {
                            m.insert(key, s);
                        }
                    }
                    _ => return Flow::Trap("internal: map put on non-map field".to_owned()),
                },
                _ => return Flow::Trap("internal: map put on non-struct".to_owned()),
            }
        }
    }
    Flow::Next
}

#[allow(clippy::too_many_arguments)]
fn eval_slice_store(
    env: &mut Env<'_>,
    id: usize,
    idx_expr: &Expr,
    val_expr: &Expr,
    line: usize,
    col: usize,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Flow {
    let idx = match eval_expr(env, idx_expr, locals, caller_locals, false) {
        Ok(Val::Int(n)) => n,
        Ok(_) => return Flow::Trap("internal: slice store index type".to_owned()),
        Err(f) => return f,
    };
    let (owner, start, len) = match read_var(locals, caller_locals, id, line, col) {
        Ok(Val::SliceMutRef { owner, start, len }) => (owner, start, len),
        Ok(_) => return Flow::Trap("internal: slice store on a read-only slice".to_owned()),
        Err(f) => return f,
    };
    if idx < 0 || idx >= len {
        return trap("array index out of bounds", line, col);
    }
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
        Some(Val::Moved) => return trap("use of moved value", line, col),
        _ => return Flow::Trap("internal: slice store on non-vector owner".to_owned()),
    }
    Flow::Next
}

#[allow(clippy::too_many_arguments)]
fn eval_gvec_store(
    env: &mut Env<'_>,
    id: usize,
    idx_expr: &Expr,
    val_expr: &Expr,
    elem_ty: Type,
    line: usize,
    col: usize,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Flow {
    let idx = match eval_expr(env, idx_expr, locals, caller_locals, false) {
        Ok(Val::Int(n)) => n,
        Ok(_) => return Flow::Trap("internal: index not i64".to_owned()),
        Err(f) => return f,
    };
    let len = match locals.get(&id) {
        Some(Val::VecI(v)) => v.len(),
        Some(Val::VecF(v)) => v.len(),
        Some(Val::VecS(v)) => v.len(),
        Some(Val::VecG(v)) => v.len(),
        Some(Val::Moved) => return trap("use of moved vector", line, col),
        _ => return Flow::Trap("internal: store on non-vec".to_owned()),
    };
    if idx < 0 || (idx as usize) >= len {
        return trap("array index out of bounds", line, col);
    }
    let moving = is_owned_type(elem_ty, &env.program.structs, &env.program.enums);
    let val = match eval_expr(env, val_expr, locals, caller_locals, moving) {
        Ok(v) => v,
        Err(f) => return f,
    };
    let replaced = match locals.get_mut(&id) {
        Some(Val::VecI(v)) => match val {
            Val::Int(n) => Some(Val::Int(std::mem::replace(&mut v[idx as usize], n))),
            _ => return Flow::Trap("internal: vec store type".to_owned()),
        },
        Some(Val::VecF(v)) => match val {
            Val::Float(x) => Some(Val::Float(std::mem::replace(&mut v[idx as usize], x))),
            _ => return Flow::Trap("internal: f64vec store type".to_owned()),
        },
        Some(Val::VecS(v)) => match val {
            Val::Str(s) => Some(Val::Str(std::mem::replace(&mut v[idx as usize], s))),
            _ => return Flow::Trap("internal: strvec store type".to_owned()),
        },
        Some(Val::VecG(v)) => Some(std::mem::replace(&mut v[idx as usize], val)),
        Some(Val::Moved) => return trap("use of moved vector", line, col),
        _ => return Flow::Trap("internal: gvec store on non-vec".to_owned()),
    };
    if let Some(old) = replaced
        && let Err(flow) = release_val(env, old, elem_ty)
    {
        return flow;
    }
    Flow::Next
}

#[allow(clippy::too_many_arguments)]
fn eval_vec_insert(
    env: &mut Env<'_>,
    id: usize,
    index_expr: &Expr,
    value_expr: &Expr,
    elem_ty: Type,
    line: usize,
    col: usize,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Flow {
    let index = match eval_expr(env, index_expr, locals, caller_locals, false) {
        Ok(Val::Int(n)) => n,
        Ok(_) => return Flow::Trap("internal: insert index type".to_owned()),
        Err(f) => return f,
    };
    let string_elem = elem_ty == Type::String;
    let moving = !string_elem && is_owned_type(elem_ty, &env.program.structs, &env.program.enums);
    let value = match eval_expr(env, value_expr, locals, caller_locals, moving) {
        Ok(v) => v,
        Err(f) => return f,
    };
    let in_bounds = |len: usize| index >= 0 && (index as usize) <= len;
    match locals.get_mut(&id) {
        Some(Val::VecI(v)) => match value {
            Val::Int(n) => {
                if !in_bounds(v.len()) {
                    return trap("vector insert index out of bounds", line, col);
                }
                v.insert(index as usize, n);
            }
            _ => return Flow::Trap("internal: vec insert type".to_owned()),
        },
        Some(Val::VecS(v)) => match value {
            Val::Str(s) => {
                if !in_bounds(v.len()) {
                    return trap("vector insert index out of bounds", line, col);
                }
                v.insert(index as usize, s);
            }
            _ => return Flow::Trap("internal: vec insert type".to_owned()),
        },
        Some(Val::VecF(v)) => match value {
            Val::Float(x) => {
                if !in_bounds(v.len()) {
                    return trap("vector insert index out of bounds", line, col);
                }
                v.insert(index as usize, x);
            }
            _ => return Flow::Trap("internal: vec insert type".to_owned()),
        },
        Some(Val::VecG(v)) => {
            if !in_bounds(v.len()) {
                return trap("vector insert index out of bounds", line, col);
            }
            v.insert(index as usize, value);
        }
        Some(Val::Moved) => return trap("use of moved vector", line, col),
        _ => return Flow::Trap("internal: insert target".to_owned()),
    }
    Flow::Next
}
