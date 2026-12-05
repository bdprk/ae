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

pub(super) fn map_val_ref<'a>(
    place: &MapPlace,
    locals: &'a mut HashMap<usize, Val>,
    caller_locals: &'a mut Option<&mut HashMap<usize, Val>>,
) -> Result<MapVal<'a>, Flow> {
    let slot: Option<&mut Val> = match place {
        MapPlace::Var(id, _) | MapPlace::VarBorrow(id, _) => locals.get_mut(id),
        MapPlace::Pointer(..) => {
            return Err(Flow::Trap("map calls over a heap slot cannot run in the interpreter; run the compiled program".to_owned()))
        }
        MapPlace::Field(id, fname, _) | MapPlace::FieldPtr(id, fname, _) => match locals.get_mut(id) {
            Some(Val::Struct(_, fields)) => fields.get_mut(fname),
            _ => None,
        },
    };
    let slot = slot.or_else(|| match (place, caller_locals.as_deref_mut()) {
        (MapPlace::Var(id, _), Some(caller)) => caller.get_mut(id),
        (MapPlace::Field(id, fname, _), Some(caller)) => match caller.get_mut(id) {
            Some(Val::Struct(_, fields)) => fields.get_mut(fname),
            _ => None,
        },
        _ => None,
    });
    match (place, slot) {
        (_, Some(Val::Map(m))) => Ok(MapVal::MapI(m)),
        (_, Some(Val::MapF(m))) => Ok(MapVal::MapF(m)),
        (_, Some(Val::MapS(m))) => Ok(MapVal::MapS(m)),
        (_, Some(Val::IMap(m))) => Ok(MapVal::IMapI(m)),
        (_, Some(Val::IMapS(m))) => Ok(MapVal::IMapS(m)),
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

// The map a place names, resolved through the locals: whether the key is
// present, looked up through the same place resolution as the value above.
pub(super) fn m_contains_ref(place: &MapPlace, locals: &HashMap<usize, Val>, caller_locals: &Option<&mut HashMap<usize, Val>>, key: &str) -> bool {
    let slot: Option<&Val> = match place {
        MapPlace::Var(id, _) | MapPlace::VarBorrow(id, _) => locals.get(id),
        // A heap-slot map cannot construct here (externs trap); the read
        // answer is simply no.
        MapPlace::Pointer(..) => None,
        MapPlace::Field(id, fname, _) | MapPlace::FieldPtr(id, fname, _) => match locals.get(id) {
            Some(Val::Struct(_, fields)) => fields.get(fname),
            _ => None,
        },
    };
    let slot = slot.or_else(|| match (place, caller_locals.as_deref()) {
        (MapPlace::Var(id, _), Some(caller)) => caller.get(id),
        (MapPlace::Field(id, fname, _), Some(caller)) => match caller.get(id) {
            Some(Val::Struct(_, fields)) => fields.get(fname),
            _ => None,
        },
        _ => None,
    });
    match slot {
        Some(Val::Map(m)) => m.contains_key(key),
        Some(Val::MapF(m)) => m.contains_key(key),
        Some(Val::MapS(m)) => m.contains_key(key),
        Some(Val::IMap(m)) => m.contains_key(key),
        Some(Val::IMapS(m)) => m.contains_key(key),
        _ => false,
    }
}

pub(super) fn trap(msg: &str, line: usize, col: usize) -> Flow {
    // The exact format the compiled binary's runtime prints
    // (`ae:%zu:%zu: %s`, runtime.c): the interp's trap output must be
    // indistinguishable from it, prefix included (differential contract).
    Flow::Trap(format!("ae:{line}:{col}: {msg}"))
}
