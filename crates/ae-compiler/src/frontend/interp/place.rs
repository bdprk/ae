//! Field places, releases and pattern extraction.

use super::*;

pub(super) fn release_frees(
    env: &mut Env<'_>,
    locals: &mut HashMap<usize, Val>,
    frees: &[(usize, Type)],
) -> Result<(), Flow> {
    for (id, ty) in frees {
        if let Some(val) = locals.get(id).cloned() {
            locals.insert(*id, Val::Moved);
            release_val(env, val, *ty)?;
        }
    }
    Ok(())
}

/// Read a struct field's value out of the frame. A slot holding a `&mut`
/// struct reference resolves through the caller's frame.
pub(super) fn field_place_get(
    locals: &HashMap<usize, Val>,
    caller_locals: &Option<&mut HashMap<usize, Val>>,
    slot: usize,
    path: &[(String, Type)],
) -> Option<Val> {
    let container = match locals.get(&slot)? {
        Val::Ref(target) => caller_locals.as_ref()?.get(target)?,
        other => other,
    };
    field_path_ref(container, path).cloned()
}

/// Walk a struct field path; every step must be a struct field.
fn field_path_ref<'a>(container: &'a Val, path: &[(String, Type)]) -> Option<&'a Val> {
    let mut current = container;
    for (name, _) in path {
        let Val::Struct(_, fields) = current else { return None };
        current = fields.get(name)?;
    }
    Some(current)
}

/// Resolve a field path to a mutable place, following a `&mut` reference
/// through the caller's frame (method receivers and `&mut` parameters).
pub(super) fn field_place_get_mut<'a>(
    locals: &'a mut HashMap<usize, Val>,
    caller_locals: &'a mut Option<&mut HashMap<usize, Val>>,
    slot: usize,
    path: &[String],
) -> Option<&'a mut Val> {
    let target = match locals.get(&slot) {
        Some(Val::Ref(target)) => Some(*target),
        _ => None,
    };
    match target {
        Some(target) => caller_locals
            .as_deref_mut()?
            .get_mut(&target)
            .and_then(|root| field_path_mut(root, path)),
        None => locals
            .get_mut(&slot)
            .and_then(|root| field_path_mut(root, path)),
    }
}

fn field_path_mut<'a>(container: &'a mut Val, path: &[String]) -> Option<&'a mut Val> {
    let mut current = container;
    for name in path {
        current = match current {
            Val::Struct(_, fields) => fields.get_mut(name)?,
            _ => return None,
        };
    }
    Some(current)
}

/// Write a struct field back; returns whether a struct storage was found.
pub(super) fn field_place_put(
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
    slot: usize,
    path: &[(String, Type)],
    value: Val,
) -> bool {
    let target = match locals.get(&slot) {
        Some(Val::Ref(target)) => Some(*target),
        _ => None,
    };
    match target {
        Some(target) => match caller_locals.as_mut() {
            Some(map) => put_field(map, target, path, value),
            None => false,
        },
        None => put_field(locals, slot, path, value),
    }
}

fn put_field(map: &mut HashMap<usize, Val>, slot: usize, path: &[(String, Type)], value: Val) -> bool {
    match map.get_mut(&slot) {
        Some(Val::Struct(_, fields)) => insert_field_path(fields, path, value),
        _ => false,
    }
}

pub(super) fn insert_field_path(fields: &mut HashMap<String, Val>, path: &[(String, Type)], value: Val) -> bool {
    let Some(((name, _), rest)) = path.split_first() else { return false };
    if rest.is_empty() {
        fields.insert(name.clone(), value);
        return true;
    }
    match fields.get_mut(name) {
        Some(Val::Struct(_, inner)) => insert_field_path(inner, rest, value),
        _ => false,
    }
}

pub(super) fn release_val_inferred(env: &mut Env<'_>, val: Val) -> Result<(), Flow> {
    match val {
        Val::Struct(sid, _) => release_val(env, val, Type::Struct(sid)),
        Val::Enum(eid, _, _) => release_val(env, val, Type::Enum("", eid)),
        Val::VecG(values) => {
            for value in values {
                release_val_inferred(env, value)?;
            }
            Ok(())
        }
        Val::TaskScope(_) => release_val(env, val, Type::TaskScope),
        _ => Ok(()),
    }
}

pub(super) fn release_val(env: &mut Env<'_>, val: Val, ty: Type) -> Result<(), Flow> {
    if matches!(val, Val::Moved) || is_copy_type(ty, &env.program.structs, &env.program.enums) {
        return Ok(());
    }
    match (ty, val) {
        (Type::TaskScope, Val::TaskScope(eid)) => drain_exec_queue(env, eid).map(|_| ()),
        // An owned element releases through its own type, in element order,
        // exactly like the runtime's `ae_gvec_release` drop loop.
        (Type::Vector(id), Val::VecG(values)) => {
            let element = env.program.ctx.vector_elem(id);
            for value in values {
                release_val(env, value, element)?;
            }
            Ok(())
        }
        (Type::Struct(sid), Val::Struct(_, mut fields)) => {
            let def = env.program.structs[sid].clone();
            if let Some(drop_id) = def.drop_fn
                && let Some(drop_fn) = env.fns.get(&drop_id).copied()
            {
                let mut holder: HashMap<usize, Val> = HashMap::from([(0, Val::Struct(sid, fields))]);
                let mut callee_locals: HashMap<usize, Val> = drop_fn
                    .params
                    .first()
                    .map(|(pid, _)| (*pid, Val::Ref(0)))
                    .into_iter()
                    .collect();
                let mut parent = Some(&mut holder);
                match eval_stmts(env, &drop_fn.body, &mut callee_locals, &mut parent) {
                    Flow::Next | Flow::Return(_) => {}
                    other => return Err(other),
                }
                fields = match holder.remove(&0) {
                    Some(Val::Struct(_, updated)) => updated,
                    _ => HashMap::new(),
                };
            }
            for (fname, fty) in &def.fields {
                if let Some(fval) = fields.remove(fname) {
                    release_val(env, fval, *fty)?;
                }
            }
            Ok(())
        }
        (Type::Enum(_, eid), Val::Enum(_, vidx, payloads)) => {
            let def = env.program.enums[eid].clone();
            if let Some((_, field_tys)) = def.variants.get(vidx) {
                for (pval, fty) in payloads.into_iter().zip(field_tys.iter()) {
                    release_val(env, pval, *fty)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

pub(super) fn interp_pattern_matches(pattern: &CompiledPattern, val: &Val) -> bool {
    match pattern {
        CompiledPattern::Wildcard | CompiledPattern::Binding => true,
        CompiledPattern::Variant { variant, fields, .. } => {
            let Val::Enum(_, vidx, payloads) = val else {
                return false;
            };
            if *vidx != *variant {
                return false;
            }
            fields
                .iter()
                .all(|(idx, _, subpat)| payloads.get(*idx).is_some_and(|p| interp_pattern_matches(subpat, p)))
        }
    }
}

pub(super) fn interp_extract_path<'a>(mut val: &'a Val, path: &[(usize, usize)]) -> Option<&'a Val> {
    for &(_, field_idx) in path {
        let Val::Enum(_, _, payloads) = val else {
            return None;
        };
        val = payloads.get(field_idx)?;
    }
    Some(val)
}
