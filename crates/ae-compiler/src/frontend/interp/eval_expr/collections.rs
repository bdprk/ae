//! Vector, array, slice, and map expression evaluation.

use std::collections::HashMap;

use super::super::*;

pub(super) fn eval_collection_expr(
    env: &mut Env<'_>,
    expr: &Expr,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Result<Val, Flow> {
    match expr {
        Expr::VecLit(values, ty, _, _) => match ty {
            Type::Vector(id) => match env.program.ctx.vector_elem(*id) {
                Type::Int(IntTy::I64) => {
                    let mut out = Vec::with_capacity(values.len());
                    for v in values {
                        if let Val::Int(n) = eval_expr(env, v, locals, caller_locals, false)? {
                            out.push(n);
                        }
                    }
                    Ok(Val::VecI(out))
                }
                Type::Float(FloatTy::F64) => {
                    let mut out = Vec::with_capacity(values.len());
                    for v in values {
                        if let Val::Float(x) = eval_expr(env, v, locals, caller_locals, false)? {
                            out.push(x);
                        }
                    }
                    Ok(Val::VecF(out))
                }
                Type::String => {
                    let mut out = Vec::with_capacity(values.len());
                    for v in values {
                        let moving = matches!(v, Expr::Variable(..));
                        match eval_expr(env, v, locals, caller_locals, moving)? {
                            Val::Str(s) => out.push(s),
                            _ => {
                                return Err(Flow::Trap(
                                    "internal: string vec literal element".to_owned(),
                                ))
                            }
                        }
                    }
                    Ok(Val::VecS(out))
                }
                elem => {
                    let mut out = Vec::with_capacity(values.len());
                    let moving = is_owned_type(elem, &env.program.structs, &env.program.enums);
                    for v in values {
                        out.push(eval_expr(env, v, locals, caller_locals, moving)?);
                    }
                    Ok(Val::VecG(out))
                }
            },
            _ => Err(Flow::Trap(
                "internal: unsupported vec literal type".to_owned(),
            )),
        },
        Expr::StrVecNew(_, _) => Ok(Val::VecS(Vec::new())),
        Expr::F64VecNew(_, _) => Ok(Val::VecF(Vec::new())),
        Expr::Index(id, len, idx_expr, line, col, _) => {
            let idx = match eval_expr(env, idx_expr, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: index type".to_owned())),
            };
            if idx < 0 || (idx as usize) >= *len {
                return Err(trap("array index out of bounds", *line, *col));
            }
            match read_var(locals, caller_locals, *id, *line, *col)? {
                Val::Array(arr) => Ok(arr[idx as usize].clone()),
                _ => Err(Flow::Trap("internal: array index on non-array".to_owned())),
            }
        }
        Expr::VecIndex(id, idx_expr, line, col, _, _) => {
            let idx = match eval_expr(env, idx_expr, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: vec index type".to_owned())),
            };
            match read_var(locals, caller_locals, *id, *line, *col)? {
                Val::VecI(v) => {
                    if idx < 0 || (idx as usize) >= v.len() {
                        return Err(trap("array index out of bounds", *line, *col));
                    }
                    Ok(Val::Int(v[idx as usize]))
                }
                Val::VecF(v) => {
                    if idx < 0 || (idx as usize) >= v.len() {
                        return Err(trap("array index out of bounds", *line, *col));
                    }
                    Ok(Val::Float(v[idx as usize]))
                }
                Val::VecG(v) => {
                    if idx < 0 || (idx as usize) >= v.len() {
                        return Err(trap("array index out of bounds", *line, *col));
                    }
                    Ok(v[idx as usize].clone())
                }
                _ => Err(Flow::Trap("internal: vec index on non-vec".to_owned())),
            }
        }
        Expr::VecIndexOf(base, idx_expr, line, col, _) => {
            let idx = match eval_expr(env, idx_expr, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: vec index type".to_owned())),
            };
            match eval_expr(env, base, locals, caller_locals, false)? {
                Val::VecI(v) => {
                    if idx < 0 || (idx as usize) >= v.len() {
                        return Err(trap("array index out of bounds", *line, *col));
                    }
                    Ok(Val::Int(v[idx as usize]))
                }
                Val::VecF(v) => {
                    if idx < 0 || (idx as usize) >= v.len() {
                        return Err(trap("array index out of bounds", *line, *col));
                    }
                    Ok(Val::Float(v[idx as usize]))
                }
                Val::VecS(v) => {
                    if idx < 0 || (idx as usize) >= v.len() {
                        return Err(trap("array index out of bounds", *line, *col));
                    }
                    Ok(Val::Str(v[idx as usize].clone()))
                }
                Val::VecG(v) => {
                    if idx < 0 || (idx as usize) >= v.len() {
                        return Err(trap("array index out of bounds", *line, *col));
                    }
                    Ok(v[idx as usize].clone())
                }
                _ => Err(Flow::Trap("internal: vec index on non-vec".to_owned())),
            }
        }
        Expr::SliceOf(slot, source, ..) => {
            let value = read_var(locals, caller_locals, *slot, 0, 0)?;
            let elements = match (*source, value) {
                (Type::Slice(_), Val::Slice(values)) => values,
                (Type::ArrayOf(..), Val::Array(values)) => values,
                (_, Val::VecI(values)) => values.into_iter().map(Val::Int).collect(),
                (_, Val::VecF(values)) => values.into_iter().map(Val::Float).collect(),
                (_, Val::VecS(values)) => values.into_iter().map(Val::Str).collect(),
                (_, Val::VecG(values)) => values,
                _ => return Err(Flow::Trap("internal: slice source kind".to_owned())),
            };
            Ok(Val::Slice(elements))
        }
        Expr::SliceIndex(slot, idx_expr, line, col, _) => {
            let idx = match eval_expr(env, idx_expr, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: slice index type".to_owned())),
            };
            match read_var(locals, caller_locals, *slot, *line, *col)? {
                Val::Slice(values) => {
                    if idx < 0 || (idx as usize) >= values.len() {
                        return Err(trap("array index out of bounds", *line, *col));
                    }
                    Ok(values[idx as usize].clone())
                }
                Val::SliceMutRef { owner, start, len } => {
                    if idx < 0 || idx >= len {
                        return Err(trap("array index out of bounds", *line, *col));
                    }
                    let abs = (start + idx) as usize;
                    let Some(caller) = caller_locals.as_ref() else {
                        return Err(Flow::Trap("internal: dangling mutable slice".to_owned()));
                    };
                    let value = match caller.get(&owner) {
                        Some(Val::VecI(values)) => values.get(abs).copied().map(Val::Int),
                        Some(Val::VecF(values)) => values.get(abs).copied().map(Val::Float),
                        Some(Val::VecS(values)) => values.get(abs).cloned().map(Val::Str),
                        Some(Val::VecG(values)) => values.get(abs).cloned(),
                        Some(Val::Array(values)) => values.get(abs).cloned(),
                        Some(Val::Moved) => return Err(trap("use of moved value", *line, *col)),
                        _ => None,
                    };
                    value.ok_or_else(|| trap("array index out of bounds", *line, *col))
                }
                _ => Err(Flow::Trap("internal: slice index on non-slice".to_owned())),
            }
        }
        Expr::SliceRange(slot, source, _, start, end, line, col) => {
            let start = match eval_expr(env, start, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: slice range bound type".to_owned())),
            };
            let end = match eval_expr(env, end, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: slice range bound type".to_owned())),
            };
            let value = read_var(locals, caller_locals, *slot, *line, *col)?;
            let elements = match (*source, value) {
                (Type::Slice(_), Val::Slice(values)) => values,
                (Type::ArrayOf(..), Val::Array(values)) => values,
                (_, Val::VecI(values)) => values.into_iter().map(Val::Int).collect(),
                (_, Val::VecF(values)) => values.into_iter().map(Val::Float).collect(),
                (_, Val::VecS(values)) => values.into_iter().map(Val::Str).collect(),
                (_, Val::VecG(values)) => values,
                _ => return Err(Flow::Trap("internal: slice source kind".to_owned())),
            };
            if start < 0 || end < start || end as usize > elements.len() {
                return Err(trap("slice range out of bounds", *line, *col));
            }
            Ok(Val::Slice(elements[start as usize..end as usize].to_vec()))
        }
        Expr::StrVecIndex(id, idx_expr, line, col, _) => {
            let idx = match eval_expr(env, idx_expr, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: strvec index type".to_owned())),
            };
            match read_var(locals, caller_locals, *id, *line, *col)? {
                Val::VecS(v) => {
                    if idx < 0 || (idx as usize) >= v.len() {
                        return Err(trap("array index out of bounds", *line, *col));
                    }
                    Ok(Val::Str(v[idx as usize].clone()))
                }
                _ => Err(Flow::Trap("internal: strvec index on non-vec".to_owned())),
            }
        }
        Expr::Len(inner, line, col) => match eval_expr(env, inner, locals, caller_locals, false)? {
            Val::Str(s) => Ok(Val::Int(s.len() as i64)),
            Val::VecI(v) => Ok(Val::Int(v.len() as i64)),
            Val::VecS(v) => Ok(Val::Int(v.len() as i64)),
            Val::VecF(v) => Ok(Val::Int(v.len() as i64)),
            Val::VecG(v) => Ok(Val::Int(v.len() as i64)),
            Val::Slice(v) => Ok(Val::Int(v.len() as i64)),
            Val::SliceMutRef { len, .. } => Ok(Val::Int(len)),
            Val::Array(v) => Ok(Val::Int(v.len() as i64)),
            Val::Map(m) => Ok(Val::Int(m.len() as i64)),
            Val::MapF(m) => Ok(Val::Int(m.len() as i64)),
            Val::MapS(m) => Ok(Val::Int(m.len() as i64)),
            Val::IMap(m) => Ok(Val::Int(m.len() as i64)),
            Val::IMapS(m) => Ok(Val::Int(m.len() as i64)),
            Val::IMapF(m) => Ok(Val::Int(m.len() as i64)),
            Val::MapG(m) => Ok(Val::Int(m.len() as i64)),
            Val::Moved => Err(trap("use of moved value", *line, *col)),
            _ => Err(Flow::Trap("internal: len on unsupported value".to_owned())),
        },
        Expr::MapNew(_, _, kind, _) => match kind {
            MapKind::Int => Ok(Val::Map(HashMap::new())),
            MapKind::Float => Ok(Val::MapF(HashMap::new())),
            MapKind::Str => Ok(Val::MapS(HashMap::new())),
            MapKind::IInt => Ok(Val::IMap(HashMap::new())),
            MapKind::IStr => Ok(Val::IMapS(HashMap::new())),
            MapKind::IFloat => Ok(Val::IMapF(HashMap::new())),
            MapKind::Generic => Ok(Val::MapG(HashMap::new())),
        },
        Expr::MapHas(place, key, ..) => {
            let key = map_key(eval_expr(env, key, locals, caller_locals, false)?)?;
            match map_val_ref(env, place, locals, caller_locals)? {
                MapVal::MapI(m) => Ok(Val::Bool(m.contains_key(&key))),
                MapVal::MapF(m) => Ok(Val::Bool(m.contains_key(&key))),
                MapVal::MapS(m) => Ok(Val::Bool(m.contains_key(&key))),
                MapVal::IMapI(m) => Ok(Val::Bool(m.contains_key(&key))),
                MapVal::IMapS(m) => Ok(Val::Bool(m.contains_key(&key))),
                MapVal::IMapF(m) => Ok(Val::Bool(m.contains_key(&key))),
                MapVal::MapG(m) => Ok(Val::Bool(m.contains_key(&key))),
                _ => Err(Flow::Trap("internal: map has on non-map".to_owned())),
            }
        }
        Expr::MapRemove(place, key, ..) => {
            let key = map_key(eval_expr(env, key, locals, caller_locals, false)?)?;
            match map_val_ref(env, place, locals, caller_locals)? {
                MapVal::MapI(m) => Ok(Val::Bool(m.remove(&key).is_some())),
                MapVal::MapF(m) => Ok(Val::Bool(m.remove(&key).is_some())),
                MapVal::MapS(m) => Ok(Val::Bool(m.remove(&key).is_some())),
                MapVal::IMapI(m) => Ok(Val::Bool(m.remove(&key).is_some())),
                MapVal::IMapS(m) => Ok(Val::Bool(m.remove(&key).is_some())),
                MapVal::IMapF(m) => Ok(Val::Bool(m.remove(&key).is_some())),
                MapVal::MapG(m) => Ok(Val::Bool(m.remove(&key).is_some())),
                _ => Err(Flow::Trap("internal: map remove on non-map".to_owned())),
            }
        }
        Expr::MapGet(place, key, ty, ..) => {
            let key = map_key(eval_expr(env, key, locals, caller_locals, false)?)?;
            let _ = matches!(ty, Type::Enum(name, _) if *name == "FloatResult");
            if matches!(place.kind(), MapKind::Generic) {
                let Type::Enum(_, eid) = *ty else {
                    return Err(Flow::Trap("internal: generic map_get result".to_owned()));
                };
                let def = env.program.enums.get(eid).ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
                let ok = def.variants.iter().position(|(v, _)| v == "Ok").ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
                let err = def.variants.iter().position(|(v, _)| v == "Err").ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
                let found = match map_val_ref(env, place, locals, caller_locals)? {
                    MapVal::MapG(m) => m.get(&key).cloned(),
                    _ => return Err(Flow::Trap("internal: map get on non-map".to_owned())),
                };
                return if let Some(ok_value) = found {
                    Ok(Val::Enum(eid, ok, vec![ok_value]))
                } else {
                    Ok(Val::Enum(eid, err, vec![Val::Str("key not found".to_owned())]))
                };
            }
            let found = match map_val_ref(env, place, locals, caller_locals)? {
                MapVal::MapI(m) => m.get(&key).copied().map(Val::Int),
                MapVal::MapF(m) => m.get(&key).copied().map(Val::Float),
                MapVal::MapS(m) => m.get(&key).cloned().map(Val::Str),
                MapVal::IMapI(m) => m.get(&key).copied().map(Val::Int),
                MapVal::IMapS(m) => m.get(&key).cloned().map(Val::Str),
                MapVal::IMapF(m) => m.get(&key).copied().map(Val::Float),
                _ => return Err(Flow::Trap("internal: map get on non-map".to_owned())),
            };
            let result_name = match place.kind() {
                MapKind::Float | MapKind::IFloat => "FloatResult",
                MapKind::Str | MapKind::IStr => "ReadResult",
                _ => "IntResult",
            };
            let (eid, ok, err) = result_enum_of(env, result_name)
                .ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            if let Some(ok_value) = found {
                Ok(Val::Enum(eid, ok, vec![ok_value]))
            } else {
                Ok(Val::Enum(
                    eid,
                    err,
                    vec![Val::Str("key not found".to_owned())],
                ))
            }
        }
        Expr::MapInc(place, key, delta, ..) => {
            let key = map_key(eval_expr(env, key, locals, caller_locals, false)?)?;
            let int_delta = match eval_expr(env, delta, locals, caller_locals, false)? {
                Val::Int(n) => Some(n),
                Val::Float(_) => None,
                _ => return Err(Flow::Trap("internal: map inc type".to_owned())),
            };
            let float_delta = match eval_expr(env, delta, locals, caller_locals, false)? {
                Val::Float(x) => Some(x),
                _ => None,
            };
            match map_val_ref(env, place, locals, caller_locals)? {
                MapVal::MapI(m) => {
                    let Some(n) = int_delta else {
                        return Err(Flow::Trap("internal: map inc type".to_owned()));
                    };
                    let slot = m.entry(key).or_insert(0);
                    *slot = slot
                        .checked_add(n)
                        .ok_or_else(|| trap("integer overflow", 0, 0))?;
                    Ok(Val::Int(*slot))
                }
                MapVal::MapF(m) => {
                    let Some(x) = float_delta else {
                        return Err(Flow::Trap("internal: map inc type".to_owned()));
                    };
                    let entry = m.entry(key).or_insert(0.0);
                    *entry += x;
                    Ok(Val::Float(*entry))
                }
                MapVal::IMapI(m) => {
                    let Some(n) = int_delta else {
                        return Err(Flow::Trap("internal: map inc type".to_owned()));
                    };
                    let slot = m.entry(key).or_insert(0);
                    *slot = slot
                        .checked_add(n)
                        .ok_or_else(|| trap("integer overflow", 0, 0))?;
                    Ok(Val::Int(*slot))
                }
                MapVal::IMapF(m) => {
                    let Some(x) = float_delta else {
                        return Err(Flow::Trap("internal: map inc type".to_owned()));
                    };
                    let entry = m.entry(key).or_insert(0.0);
                    *entry += x;
                    Ok(Val::Float(*entry))
                }
                _ => Err(Flow::Trap("internal: map inc on non-map".to_owned())),
            }
        }
        Expr::MapKeys(place, ..) => match map_val_ref(env, place, locals, caller_locals)? {
            MapVal::MapI(m) => {
                let mut keys: Vec<String> = m.keys().cloned().collect();
                keys.sort();
                Ok(Val::VecS(keys))
            }
            MapVal::MapF(m) => {
                let mut keys: Vec<String> = m.keys().cloned().collect();
                keys.sort();
                Ok(Val::VecS(keys))
            }
            MapVal::MapS(m) => {
                let mut keys: Vec<String> = m.keys().cloned().collect();
                keys.sort();
                Ok(Val::VecS(keys))
            }
            MapVal::IMapI(m) => {
                let mut keys: Vec<i64> = m.keys().filter_map(|k| k.parse().ok()).collect();
                keys.sort_unstable();
                Ok(Val::VecI(keys))
            }
            MapVal::IMapS(m) => {
                let mut keys: Vec<i64> = m.keys().filter_map(|k| k.parse().ok()).collect();
                keys.sort_unstable();
                Ok(Val::VecI(keys))
            }
            MapVal::IMapF(m) => {
                let mut keys: Vec<i64> = m.keys().filter_map(|k| k.parse().ok()).collect();
                keys.sort_unstable();
                Ok(Val::VecI(keys))
            }
            MapVal::MapG(m) => {
                if place.key_is_int(&env.program.ctx) {
                    let mut keys: Vec<i64> = m.keys().filter_map(|k| k.parse().ok()).collect();
                    keys.sort_unstable();
                    Ok(Val::VecI(keys))
                } else {
                    let mut keys: Vec<String> = m.keys().cloned().collect();
                    keys.sort();
                    Ok(Val::VecS(keys))
                }
            }
            _ => Err(Flow::Trap("internal: keys on non-map".to_owned())),
        },
        Expr::MapValues(place, ..) => match map_val_ref(env, place, locals, caller_locals)? {
            MapVal::MapI(m) => {
                let mut keys: Vec<String> = m.keys().cloned().collect();
                keys.sort();
                Ok(Val::VecI(keys.iter().map(|k| m[k]).collect()))
            }
            MapVal::MapF(m) => {
                let mut keys: Vec<String> = m.keys().cloned().collect();
                keys.sort();
                Ok(Val::VecF(keys.iter().map(|k| m[k]).collect()))
            }
            MapVal::MapS(m) => {
                let mut keys: Vec<String> = m.keys().cloned().collect();
                keys.sort();
                Ok(Val::VecS(keys.iter().map(|k| m[k].clone()).collect()))
            }
            MapVal::IMapI(m) => {
                let mut keys: Vec<i64> = m.keys().filter_map(|k| k.parse().ok()).collect();
                keys.sort_unstable();
                Ok(Val::VecI(keys.iter().map(|k| m[&k.to_string()]).collect()))
            }
            MapVal::IMapS(m) => {
                let mut keys: Vec<i64> = m.keys().filter_map(|k| k.parse().ok()).collect();
                keys.sort_unstable();
                Ok(Val::VecS(keys.iter().map(|k| m[&k.to_string()].clone()).collect()))
            }
            MapVal::IMapF(m) => {
                let mut keys: Vec<i64> = m.keys().filter_map(|k| k.parse().ok()).collect();
                keys.sort_unstable();
                Ok(Val::VecF(keys.iter().map(|k| m[&k.to_string()]).collect()))
            }
            MapVal::MapG(m) => {
                if place.key_is_int(&env.program.ctx) {
                    let mut keys: Vec<i64> = m.keys().filter_map(|k| k.parse().ok()).collect();
                    keys.sort_unstable();
                    Ok(Val::VecG(keys.iter().map(|k| m[&k.to_string()].clone()).collect()))
                } else {
                    let mut keys: Vec<String> = m.keys().cloned().collect();
                    keys.sort();
                    Ok(Val::VecG(keys.iter().map(|k| m[k].clone()).collect()))
                }
            }
            _ => Err(Flow::Trap("internal: values on non-map".to_owned())),
        },
        _ => Err(Flow::Trap("internal: unexpected collection expression".to_owned())),
    }
}

pub(super) fn eval_field_access(
    env: &mut Env<'_>,
    base: &Expr,
    fname: &str,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Result<Val, Flow> {
    let base_val = eval_expr(env, base, locals, caller_locals, false)?;
    match base_val {
        Val::Struct(_, fields) => fields
            .get(fname)
            .cloned()
            .ok_or_else(|| Flow::Trap(format!("internal: missing field {fname}"))),
        Val::Ref(target_id) => {
            let Some(caller) = caller_locals.as_ref() else {
                return Err(Flow::Trap(
                    "internal: dangling reference in interpreter".to_owned(),
                ));
            };
            match caller.get(&target_id) {
                Some(Val::Struct(_, fields)) => fields
                    .get(fname)
                    .cloned()
                    .ok_or_else(|| Flow::Trap(format!("internal: missing field {fname}"))),
                _ => Err(Flow::Trap("internal: field access on non-struct".to_owned())),
            }
        }
        _ => Err(Flow::Trap("internal: field access on non-struct".to_owned())),
    }
}

/// The map key as the interpreter stores it: a string key verbatim, an i64
/// key in its decimal spelling (injective within one map).
fn map_key(value: Val) -> Result<String, Flow> {
    match value {
        Val::Str(key) => Ok(key),
        Val::Int(key) => Ok(key.to_string()),
        _ => Err(Flow::Trap("internal: map key type".to_owned())),
    }
}
