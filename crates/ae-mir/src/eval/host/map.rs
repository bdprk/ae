//! Map builtins for the MIR host adapter.

use super::{as_int, as_map, dest_ty, need, wrap_result};
use crate::eval::{MapKey, MirEvalError, MirValue};
use crate::ir::BasicBlockId;
use ae_ty::TyKind;

pub(super) fn map_key(block: BasicBlockId, value: &MirValue) -> Result<MapKey, MirEvalError> {
    MapKey::from_value(value).ok_or_else(|| MirEvalError::TypeMismatch {
        block,
        detail: format!("invalid map key {value:?}"),
    })
}

pub(super) fn map_get(
    body: &crate::ir::Body,
    dest: &crate::ir::Place,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let map = as_map(block, need(block, args, 0, "map_get")?)?;
    let key = map_key(block, need(block, args, 1, "map_get")?)?;
    match map.borrow().iter().find(|(k, _)| *k == key) {
        Some((_, value)) => wrap_result(body, dest, block, true, value.clone()),
        None => wrap_result(
            body,
            dest,
            block,
            false,
            MirValue::String("key not found".to_string()),
        ),
    }
}

pub(super) fn map_inc(block: BasicBlockId, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    let map = as_map(block, need(block, args, 0, "map_inc")?)?;
    let key = map_key(block, need(block, args, 1, "map_inc")?)?;
    let delta = need(block, args, 2, "map_inc")?.peel();
    let mut entries = map.borrow_mut();
    if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| *k == key) {
        match (slot.peel(), delta) {
            (MirValue::Float(cur, ty), MirValue::Float(add, _)) => {
                *slot = MirValue::Float(cur + add, ty);
                Ok(slot.clone())
            }
            (MirValue::Float(cur, ty), MirValue::Int(add, _)) => {
                *slot = MirValue::Float(cur + add as f64, ty);
                Ok(slot.clone())
            }
            (_, delta) => {
                let cur = as_int(block, slot)?;
                let add = as_int(block, &delta)?;
                *slot = MirValue::i64((cur + add) as i64);
                Ok(slot.clone())
            }
        }
    } else {
        entries.push((key, delta.clone()));
        Ok(delta)
    }
}

pub(super) fn map_keys(
    body: &crate::ir::Body,
    dest: &crate::ir::Place,
    block: BasicBlockId,
    value: &MirValue,
) -> Result<MirValue, MirEvalError> {
    let map = as_map(block, value)?;
    let as_string = matches!(
        dest_ty(body, dest),
        Some(TyKind::Vector(id)) if body.meta.vector_elems.get(&id) == Some(&TyKind::String)
    );
    let mut keys: Vec<_> = map
        .borrow()
        .iter()
        .map(|(k, _)| k.to_value(as_string))
        .collect();
    keys.sort_by(|a, b| match (a, b) {
        (MirValue::String(x), MirValue::String(y)) => x.cmp(y),
        (MirValue::Int(x, _), MirValue::Int(y, _)) => x.cmp(y),
        _ => std::cmp::Ordering::Equal,
    });
    Ok(MirValue::vector(keys))
}

pub(super) fn map_values(block: BasicBlockId, value: &MirValue) -> Result<MirValue, MirEvalError> {
    let map = as_map(block, value)?;
    let mut entries = map.borrow().clone();
    entries.sort_by(|(a, _), (b, _)| match (a.to_value(true), b.to_value(true)) {
        (MirValue::String(x), MirValue::String(y)) => x.cmp(&y),
        _ => std::cmp::Ordering::Equal,
    });
    Ok(MirValue::vector(
        entries.into_iter().map(|(_, v)| v).collect(),
    ))
}
