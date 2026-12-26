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
    let value = match eval_expr(env, value_expr, locals, caller_locals, false) {
        Ok(v) => v,
        Err(f) => return f,
    };
    if let MapPlace::Field(id, fname, kind, _) | MapPlace::FieldPtr(id, fname, kind, _) = place {
        let Some(slot) = super::super::place::field_place_get_mut(locals, caller_locals, *id, std::slice::from_ref(fname)) else {
            return Flow::Trap("internal: map put on non-struct".to_owned());
        };
        return store_map_value(*kind, slot, key, value);
    }
    match place {
        MapPlace::Pointer(expr, kind, _) => {
            match super::super::builtins::map_index_elem(env, expr, locals, caller_locals) {
                Ok(Some(slot)) => return store_map_value(*kind, slot, key, value),
                Ok(None) => {
                    return Flow::Trap(
                        "map put over a heap slot cannot run in the interpreter; run the compiled program"
                            .to_owned(),
                    )
                }
                Err(flow) => return flow,
            }
        }
        MapPlace::Var(id, kind, _) | MapPlace::VarBorrow(id, kind, _) => {
            let Some(slot) = locals.get_mut(id).or_else(|| {
                caller_locals.as_deref_mut().and_then(|caller| caller.get_mut(id))
            }) else {
                return Flow::Trap("internal: map put on non-map".to_owned());
            };
            store_map_value(*kind, slot, key, value)
        }
        MapPlace::Field(..) | MapPlace::FieldPtr(..) => unreachable!("field maps handled above"),
        MapPlace::FieldPath(id, path, _, kind, _) => {
            let Some(slot) = super::super::place::field_place_get_mut(locals, caller_locals, *id, path) else {
                return Flow::Trap("internal: map put on non-struct field".to_owned());
            };
            store_map_value(*kind, slot, key, value)
        }
    }
}

fn store_map_value(kind: MapKind, slot: &mut Val, key: String, value: Val) -> Flow {
    match (kind, slot, value) {
        (MapKind::Int, Val::Map(m), Val::Int(n)) | (MapKind::IInt, Val::IMap(m), Val::Int(n)) => {
            m.insert(key, n);
        }
        (MapKind::Float, Val::MapF(m), Val::Float(x)) | (MapKind::IFloat, Val::IMapF(m), Val::Float(x)) => {
            m.insert(key, x);
        }
        (MapKind::Str, Val::MapS(m), Val::Str(s)) | (MapKind::IStr, Val::IMapS(m), Val::Str(s)) => {
            m.insert(key, s);
        }
        (MapKind::Generic, Val::MapG(m), stored) => {
            m.insert(key, stored);
        }
        _ => return Flow::Trap("internal: map put on non-map".to_owned()),
    }
    Flow::Next
}
