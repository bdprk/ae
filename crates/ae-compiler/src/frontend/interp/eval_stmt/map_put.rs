//! Map store evaluation for the interpreter statement evaluator.

use std::collections::HashMap;

use super::super::*;

pub(super) fn eval_map_put(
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
    // A single map field resolves through a `&mut self`/`&mut` receiver too:
    // the place helper follows the reference into the caller's frame.
    if let MapPlace::Field(id, fname, kind) | MapPlace::FieldPtr(id, fname, kind) = place {
        let Some(value) = super::super::place::field_place_get_mut(locals, caller_locals, *id, std::slice::from_ref(fname)) else {
            return Flow::Trap("internal: map put on non-struct".to_owned());
        };
        match (kind, value) {
            (MapKind::Int, Val::Map(m)) | (MapKind::IInt, Val::IMap(m)) => {
                if let Some(n) = int_value { m.insert(key, n); }
            }
            (MapKind::Float, Val::MapF(m)) | (MapKind::IFloat, Val::IMapF(m)) => {
                if let Some(x) = float_value { m.insert(key, x); }
            }
            (MapKind::Str, Val::MapS(m)) | (MapKind::IStr, Val::IMapS(m)) => {
                if let Some(s) = string_value { m.insert(key, s); }
            }
            _ => return Flow::Trap("internal: map put on non-map field".to_owned()),
        }
        return Flow::Next;
    }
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
        MapPlace::Var(id, MapKind::IFloat) | MapPlace::VarBorrow(id, MapKind::IFloat) => {
            match locals.get_mut(id) {
                Some(Val::IMapF(m)) => {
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
        MapPlace::Field(..) | MapPlace::FieldPtr(..) => unreachable!("field maps handled above"),
        MapPlace::FieldPath(id, path, _, kind) => {
            let Some(value) = super::super::place::field_place_get_mut(locals, caller_locals, *id, path) else {
                return Flow::Trap("internal: map put on non-struct field".to_owned());
            };
            match (kind, value) {
                (MapKind::Int, Val::Map(m)) | (MapKind::IInt, Val::IMap(m)) => {
                    if let Some(n) = int_value {
                        m.insert(key, n);
                    }
                }
                (MapKind::Float, Val::MapF(m)) => {
                    if let Some(x) = float_value {
                        m.insert(key, x);
                    }
                }
                (MapKind::IFloat, Val::IMapF(m)) => {
                    if let Some(x) = float_value {
                        m.insert(key, x);
                    }
                }
                (MapKind::Str, Val::MapS(m)) | (MapKind::IStr, Val::IMapS(m)) => {
                    if let Some(s) = string_value {
                        m.insert(key, s);
                    }
                }
                _ => return Flow::Trap("internal: map put on non-map field".to_owned()),
            }
        }
    }
    Flow::Next
}
