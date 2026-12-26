//! User `Drop` glue for the MIR evaluator.

use std::cell::RefCell;
use std::rc::Rc;

use ae_ty::TyKind;

use super::place::{drop_place, read_place, take_ref};
use super::{LocalSlot, MirEvalError, MirValue};
use crate::ir::{AggregateKind, BasicBlockId, Body, Place};
use super::module::ModuleIndex;

type DropInvoke<'a> = &'a mut dyn FnMut(&Body, Vec<MirValue>) -> Result<MirValue, MirEvalError>;

pub(super) fn run_drop(
    index: &ModuleIndex<'_>,
    body: &Body,
    block: BasicBlockId,
    place: &Place,
    slots: &mut [LocalSlot],
    invoke: DropInvoke<'_>,
) -> Result<(), MirEvalError> {
    if place.projection.is_empty()
        && matches!(
            slots.get(place.local.index()),
            Some(LocalSlot::Init(MirValue::Alias(_)))
        )
    {
        return drop_place(block, place, slots);
    }
    let ty = place_ty(body, place);
    let value = read_place(block, place, slots).ok();
    if let Some(current) = value.as_ref() {
        if place.projection.is_empty() {
            let recv = take_ref(block, place, slots)?;
            run_user_drop(index, body, ty, current, Some(recv), invoke)?;
        } else {
            run_user_drop(index, body, ty, current, None, invoke)?;
        }
    }
    drop_place(block, place, slots)?;
    if let Some(current) = value {
        release_value(index, body, ty, current, invoke)?;
    }
    Ok(())
}

pub(super) fn release_owned(
    index: &ModuleIndex<'_>,
    body: &Body,
    _block: BasicBlockId,
    value: MirValue,
    invoke: DropInvoke<'_>,
) -> Result<(), MirEvalError> {
    let ty = infer_ty(body, &value);
    run_user_drop(index, body, ty, &value, None, invoke)?;
    release_value(index, body, ty, value, invoke)
}

fn run_user_drop(
    index: &ModuleIndex<'_>,
    body: &Body,
    ty: TyKind,
    value: &MirValue,
    recv: Option<MirValue>,
    invoke: DropInvoke<'_>,
) -> Result<(), MirEvalError> {
    let (TyKind::Struct(sid) | TyKind::StructRef(sid) | TyKind::StructMut(sid)) = ty else {
        return Ok(());
    };
    if body.meta.copy_structs.contains(&sid) {
        return Ok(());
    }
    let peeled = value.peel();
    if !matches!(
        peeled,
        MirValue::Aggregate {
            kind: AggregateKind::Struct(_),
            ..
        }
    ) {
        return Ok(());
    }
    if let Some((def, _, _)) = body.meta.drop_fns.get(&sid)
        && let Some(callee) = index.body_of(*def)
    {
        let arg = recv.unwrap_or_else(|| MirValue::Alias(Rc::new(RefCell::new(peeled))));
        invoke(callee, vec![arg])?;
    }
    Ok(())
}

fn release_value(
    index: &ModuleIndex<'_>,
    body: &Body,
    ty: TyKind,
    value: MirValue,
    invoke: DropInvoke<'_>,
) -> Result<(), MirEvalError> {
    let peeled = value.into_peel();
    match ty {
        TyKind::Struct(sid) | TyKind::StructRef(sid) | TyKind::StructMut(sid) => {
            if body.meta.copy_structs.contains(&sid) {
                return Ok(());
            }
            if let MirValue::Aggregate {
                kind: AggregateKind::Struct(_),
                fields,
            } = peeled
                && let Some(layout) = body.meta.struct_layouts.get(&sid)
            {
                for (field, field_ty) in fields.into_iter().zip(layout.iter().copied()) {
                    run_user_drop(index, body, field_ty, &field, None, invoke)?;
                    release_value(index, body, field_ty, field, invoke)?;
                }
            }
            Ok(())
        }
        TyKind::Enum(_, eid) => {
            if body.meta.copy_enums.contains(&eid) {
                return Ok(());
            }
            if let MirValue::Enum { variant, fields, .. } = peeled
                && let Some(layout) = body.meta.enum_layouts.get(&eid).and_then(|v| v.get(variant))
            {
                for (field, field_ty) in fields.into_iter().zip(layout.iter().copied()) {
                    run_user_drop(index, body, field_ty, &field, None, invoke)?;
                    release_value(index, body, field_ty, field, invoke)?;
                }
            }
            Ok(())
        }
        TyKind::Slice(_) => Ok(()),
        TyKind::Vector(id) | TyKind::VectorRef(id) => {
            let elem = body.meta.vector_elems.get(&id).copied().unwrap_or(TyKind::Unit);
            if let MirValue::Vector(elems) = peeled
                && Rc::strong_count(&elems) == 1
            {
                let items = elems.borrow_mut().drain(..).collect::<Vec<_>>();
                drop(elems);
                for field in items {
                    run_user_drop(index, body, elem, &field, None, invoke)?;
                    release_value(index, body, elem, field, invoke)?;
                }
            }
            Ok(())
        }
        TyKind::MapOf(id) | TyKind::MapRef(id) => {
            let value_ty = body
                .meta.map_types
                .get(&id)
                .map(|(_, v)| *v)
                .unwrap_or(TyKind::Unit);
            if let MirValue::Map(entries) = peeled
                && Rc::strong_count(&entries) == 1
            {
                let items = entries.borrow_mut().drain(..).collect::<Vec<_>>();
                drop(entries);
                for (_, field) in items {
                    run_user_drop(index, body, value_ty, &field, None, invoke)?;
                    release_value(index, body, value_ty, field, invoke)?;
                }
            }
            Ok(())
        }
        TyKind::ArrayOf(id, _) => {
            let elem = body
                .meta.slice_elems
                .get(&id)
                .copied()
                .or_else(|| body.meta.vector_elems.get(&id).copied())
                .unwrap_or(TyKind::Unit);
            if let MirValue::Array(fields) = peeled {
                for field in fields {
                    run_user_drop(index, body, elem, &field, None, invoke)?;
                    release_value(index, body, elem, field, invoke)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn infer_ty(body: &Body, value: &MirValue) -> TyKind {
    match value.peel() {
        MirValue::Aggregate {
            kind: AggregateKind::Struct(sid),
            ..
        } => TyKind::Struct(sid),
        MirValue::Enum { def_id, .. } => TyKind::Enum("", def_id),
        MirValue::Vector(_) => body
            .meta.vector_elems
            .keys()
            .next()
            .copied()
            .map(TyKind::Vector)
            .unwrap_or(TyKind::Vector(0)),
        MirValue::Map(_) => body
            .meta.map_types
            .keys()
            .next()
            .copied()
            .map(TyKind::MapOf)
            .unwrap_or(TyKind::MapOf(0)),
        MirValue::String(_) => TyKind::String,
        MirValue::Ptr { .. } => TyKind::Ptr(0),
        _ => TyKind::Unit,
    }
}

fn place_ty(body: &Body, place: &Place) -> TyKind {
    let mut ty = body
        .locals
        .get(place.local.index())
        .map(|decl| decl.ty)
        .unwrap_or(TyKind::Unit);
    for elem in &place.projection {
        ty = match (ty, elem) {
            (
                TyKind::Struct(sid) | TyKind::StructRef(sid) | TyKind::StructMut(sid),
                crate::ir::ProjectionElem::Field(idx),
            ) => body
                .meta.struct_layouts
                .get(&sid)
                .and_then(|layout| layout.get(*idx).copied())
                .unwrap_or(TyKind::Unit),
            (TyKind::Vector(id) | TyKind::VectorRef(id), crate::ir::ProjectionElem::Index(_)) => {
                body.meta.vector_elems.get(&id).copied().unwrap_or(TyKind::Unit)
            }
            (other, crate::ir::ProjectionElem::Deref) => other,
            (other, _) => other,
        };
    }
    ty
}
