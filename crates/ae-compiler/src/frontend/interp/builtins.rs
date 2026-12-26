//! Builtin-support helpers: result/payload construction, map access and traps.

use super::*;

// A prelude payload struct (ADR-0234), resolved by name like a preset result
// enum: the struct id is fixed after loading.
pub(super) fn payload_struct_of(env: &Env, name: &str) -> Option<usize> {
    env.program.structs.iter().position(|def| def.name == name)
}

// A prelude result enum (IntResult, FloatResult, ...), resolved by name:
// its enum id and the Ok/Err variant indices in declaration order.
pub(super) fn result_enum_of(env: &Env, name: &str) -> Option<(usize, usize, usize)> {
    // The enum id is the declaration's position in the program's enum list.
    let (eid, def) = env.program.enums.iter().enumerate().find(|(_, def)| def.name == name)?;
    let ok = def.variants.iter().position(|(v, _)| v == "Ok")?;
    let err = def.variants.iter().position(|(v, _)| v == "Err")?;
    Some((eid, ok, err))
}

fn map_val_of(value: &mut Val) -> Result<MapVal<'_>, Flow> {
    match value {
        Val::Map(m) => Ok(MapVal::MapI(m)),
        Val::MapF(m) => Ok(MapVal::MapF(m)),
        Val::MapS(m) => Ok(MapVal::MapS(m)),
        Val::IMap(m) => Ok(MapVal::IMapI(m)),
        Val::IMapS(m) => Ok(MapVal::IMapS(m)),
        Val::IMapF(m) => Ok(MapVal::IMapF(m)),
        Val::MapG(m) => Ok(MapVal::MapG(m)),
        Val::Moved => Err(trap("use of moved map", 0, 0)),
        _ => Ok(MapVal::Missing),
    }
}

fn vec_slot_mut<'a>(
    locals: &'a mut HashMap<usize, Val>,
    caller_locals: &'a mut Option<&mut HashMap<usize, Val>>,
    id: usize,
) -> Option<&'a mut Val> {
    let target = match locals.get(&id) {
        Some(Val::Ref(target)) => Some(*target),
        _ => None,
    };
    match target {
        Some(target) => caller_locals.as_deref_mut()?.get_mut(&target),
        None => locals.get_mut(&id).or_else(|| caller_locals.as_deref_mut()?.get_mut(&id)),
    }
}

pub(super) fn map_index_elem<'a>(
    env: &mut Env<'_>,
    expr: &Expr,
    locals: &'a mut HashMap<usize, Val>,
    caller_locals: &'a mut Option<&mut HashMap<usize, Val>>,
) -> Result<Option<&'a mut Val>, Flow> {
    let (id, idx_expr, line, col) = match expr {
        Expr::VecIndex(id, idx_expr, line, col, _, elem) if matches!(elem, Type::MapOf(_)) => {
            (*id, idx_expr.as_ref(), *line, *col)
        }
        Expr::VecIndexOf(base, idx_expr, line, col, elem) if matches!(elem, Type::MapOf(_)) => {
            let Expr::Variable(id, ..) = base.as_ref() else {
                return Ok(None);
            };
            (*id, idx_expr.as_ref(), *line, *col)
        }
        _ => return Ok(None),
    };
    let idx = match eval_expr(env, idx_expr, locals, caller_locals, false)? {
        Val::Int(n) => n,
        _ => return Err(Flow::Trap("internal: vec index type".to_owned())),
    };
    let Some(slot) = vec_slot_mut(locals, caller_locals, id) else {
        return Ok(None);
    };
    match slot {
        Val::Moved => Err(trap("use of moved vector", line, col)),
        Val::VecG(values) => {
            if idx < 0 || (idx as usize) >= values.len() {
                return Err(trap("array index out of bounds", line, col));
            }
            Ok(Some(&mut values[idx as usize]))
        }
        _ => Ok(None),
    }
}

pub(super) fn map_val_ref<'a>(
    env: &mut Env<'_>,
    place: &MapPlace,
    locals: &'a mut HashMap<usize, Val>,
    caller_locals: &'a mut Option<&mut HashMap<usize, Val>>,
) -> Result<MapVal<'a>, Flow> {
    // A single map field also follows a `&mut self`/`&mut` receiver.
    if let MapPlace::Field(id, fname, _, _) | MapPlace::FieldPtr(id, fname, _, _) = place {
        let Some(value) = super::place::field_place_get_mut(locals, caller_locals, *id, std::slice::from_ref(fname)) else {
            return Ok(MapVal::Missing);
        };
        return map_val_of(value);
    }
    // A nested map field follows a `&mut self`/`&mut` reference through the
    // caller's frame and then walks the struct path.
    if let MapPlace::FieldPath(id, path, _, _, _) = place {
        let Some(value) = super::place::field_place_get_mut(locals, caller_locals, *id, path) else {
            return Ok(MapVal::Missing);
        };
        return map_val_of(value);
    }
    let slot: Option<&mut Val> = match place {
        MapPlace::Var(id, _, _) | MapPlace::VarBorrow(id, _, _) => locals.get_mut(id),
        MapPlace::Pointer(expr, _, _) => {
            if let Some(value) = map_index_elem(env, expr, locals, caller_locals)? {
                return map_val_of(value);
            }
            return Err(Flow::Trap("map calls over a heap slot cannot run in the interpreter; run the compiled program".to_owned()))
        }
        MapPlace::Field(..) | MapPlace::FieldPtr(..) => unreachable!("handled above"),
        MapPlace::FieldPath(..) => unreachable!("handled above"),
    };
    let slot = slot.or_else(|| match (place, caller_locals.as_deref_mut()) {
        (MapPlace::Var(id, _, _), Some(caller)) => caller.get_mut(id),
        _ => None,
    });
    match (place, slot) {
        (_, Some(Val::Map(m))) => Ok(MapVal::MapI(m)),
        (_, Some(Val::MapF(m))) => Ok(MapVal::MapF(m)),
        (_, Some(Val::MapS(m))) => Ok(MapVal::MapS(m)),
        (_, Some(Val::IMap(m))) => Ok(MapVal::IMapI(m)),
        (_, Some(Val::IMapS(m))) => Ok(MapVal::IMapS(m)),
        (_, Some(Val::IMapF(m))) => Ok(MapVal::IMapF(m)),
        (_, Some(Val::MapG(m))) => Ok(MapVal::MapG(m)),
        (_, Some(Val::Moved)) => Err(trap("use of moved map", 0, 0)),
        _ => Ok(MapVal::Missing),
    }
}

// A prelude result value: the enum type carries the name, the Ok/Err
// variant indices come from the declaration, and the payloads match the
// variant's fields. The error messages the interp produces differ from the
// C runtime's strerror text — programs cannot rely on it (ADR-55's rule).
pub(super) fn result_value(env: &Env, ty: &Type, ok: bool, payloads: Vec<Val>) -> Result<Val, Flow> {
    let Some(Type::Enum(name, _)) = Some(ty) else {
        return Err(Flow::Trap("internal: result type not an enum".to_owned()));
    };
    let Some((eid, ok_idx, err_idx)) = result_enum_of(env, name) else {
        return Err(Flow::Trap("internal: result enum missing".to_owned()));
    };
    Ok(Val::Enum(eid, if ok { ok_idx } else { err_idx }, payloads))
}

pub(super) fn trap(msg: &str, line: usize, col: usize) -> Flow {
    // The exact format the compiled binary's runtime prints
    // (`ae:%zu:%zu: %s`, runtime.c): the interp's trap output must be
    // indistinguishable from it, prefix included (differential contract).
    Flow::Trap(format!("ae:{line}:{col}: {msg}"))
}
