//! MIR `Place` emission into C lvalue/rvalue expressions.

use ae_mir::{Body, Place, ProjectionElem};
use ae_span::Span;
use ae_ty::TyKind;

use crate::CodegenError;
use crate::types::ModuleTypes;

use super::map_family;

pub(in super::super) fn emit_place(
    body: &Body,
    place: &Place,
    types: &ModuleTypes,
    deref_pointee_ty: Option<TyKind>,
) -> Result<String, CodegenError> {
    emit_place_at(body, place, types, deref_pointee_ty, None)
}

/// Like [`emit_place`], but names the source expression a bounds check inside
/// the place belongs to. `ProjectionElem::Index` carries only the index local,
/// so without a caller-supplied span the vector/slice access helpers fall back
/// to the runtime's `ae:0:0` position.
pub(in super::super) fn emit_place_at(
    body: &Body,
    place: &Place,
    types: &ModuleTypes,
    deref_pointee_ty: Option<TyKind>,
    span: Option<&Span>,
) -> Result<String, CodegenError> {
    let (line, column) = span.map(|span| (span.line, span.column)).unwrap_or((0, 0));
    let base_decl = body
        .local_decl(place.local)
        .ok_or_else(|| CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("local _{} out of bounds", place.local.0),
        })?;

    let mut expr = format!("_{}", place.local.0);
    let mut cur_ty = Some(base_decl.ty);
    let mut active_variant: Option<usize> = None;

    for (idx, elem) in place.projection.iter().enumerate() {
        let is_last = idx + 1 == place.projection.len();
        match elem {
            ProjectionElem::Downcast(v) => {
                active_variant = Some(*v);
            }
            ProjectionElem::Field(fidx) => match cur_ty {
                Some(TyKind::Struct(id)) => {
                    expr = format!("({expr}.f{fidx})");
                    cur_ty = types
                        .structs
                        .get(&id)
                        .and_then(|fs| fs.get(*fidx))
                        .and_then(|t| *t);
                }
                Some(TyKind::Closure(id)) => {
                    expr = format!("({expr}.f{fidx})");
                    cur_ty = types
                        .closures
                        .get(&id)
                        .and_then(|fs| fs.get(*fidx))
                        .and_then(|t| *t);
                }
                Some(TyKind::Enum(_, id)) => {
                    let v = active_variant.unwrap_or(0);
                    expr = format!("({expr}.u.v{v}.f{fidx})");
                    cur_ty = types
                        .enums
                        .get(&id)
                        .and_then(|vs| vs.get(&v))
                        .and_then(|fs| fs.get(*fidx))
                        .and_then(|t| *t);
                }
                other => {
                    return Err(CodegenError::UnsupportedType {
                        body_name: body.name.clone(),
                        detail: format!("cannot project Field({fidx}) on {other:?}"),
                    });
                }
            },
            ProjectionElem::Index(idx_local) => match cur_ty {
                Some(TyKind::ArrayOf(elem_id, len)) => {
                    expr = format!("({expr}.data[(size_t)_{}])", idx_local.0);
                    cur_ty = types.arrays.get(&(elem_id, len)).and_then(|t| *t);
                }
                Some(TyKind::SliceMut(elem_id)) => {
                    let elem =
                        types
                            .slice_elem(elem_id)
                            .ok_or_else(|| CodegenError::UnsupportedFeature {
                                body_name: body.name.clone(),
                                detail: format!(
                                    "slice element type for id {elem_id} is not carried on the body"
                                ),
                            })?;
                    let c_ty = types.c_type(elem);
                    expr = format!(
                        "(*(({c_ty} *)ae_slice_at_mut(&{expr}, (int64_t)_{}, (size_t){line}, (size_t){column})))",
                        idx_local.0
                    );
                    cur_ty = Some(elem);
                }
                Some(TyKind::Vector(elem_id) | TyKind::VectorRef(elem_id)) => {
                    let elem =
                        types
                            .vector_elem(elem_id)
                            .ok_or_else(|| CodegenError::UnsupportedFeature {
                                body_name: body.name.clone(),
                                detail: format!(
                                    "vector element type for id {elem_id} is not carried on the body"
                                ),
                            })?;
                    let c_ty = types.c_type(elem);
                    // A vector value takes the address of its header; a
                    // `VectorRef` local already is that pointer.
                    let recv = if matches!(cur_ty, Some(TyKind::VectorRef(_))) {
                        expr.clone()
                    } else {
                        format!("&{expr}")
                    };
                    expr = format!(
                        "(*(({c_ty} *)ae_vec_at({recv}, (int64_t)_{}, (size_t){line}, (size_t){column})))",
                        idx_local.0
                    );
                    cur_ty = Some(elem);
                }
                other => {
                    return Err(CodegenError::UnsupportedType {
                        body_name: body.name.clone(),
                        detail: format!("cannot index into {other:?}"),
                    });
                }
            },
            ProjectionElem::Deref => {
                // A view-typed result (ADR-0245): the deref of a pointer to a
                // container is the slot's own address seen through the borrow
                // type — the header must not be copied, so no read at all.
                // This decision precedes the pointee lookup, which would
                // otherwise hand back the owned twin.
                let expected = if is_last { deref_pointee_ty } else { None };
                if let Some(TyKind::VectorRef(_)) = expected {
                    expr = format!("((ae_vec *)({expr}))");
                    cur_ty = expected;
                    continue;
                }
                if let Some(TyKind::MapRef(id)) = expected {
                    let family = map_family(types, id);
                    expr = format!("(({family} *)({expr}))");
                    cur_ty = expected;
                    continue;
                }
                // A reference deref knows its pointee from the type; a raw
                // pointer uses the type the caller inferred for the place.
                let reference_pointee = match cur_ty {
                    Some(TyKind::StructRef(sid) | TyKind::StructMut(sid)) => {
                        Some(TyKind::Struct(sid))
                    }
                    Some(TyKind::VectorRef(id)) => Some(TyKind::Vector(id)),
                    Some(TyKind::Ptr(id) | TyKind::PtrMut(id)) => types.pointees.get(&id).copied(),
                    _ => None,
                };
                let target_ty = reference_pointee.or(expected);
                let pointee = target_ty.ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "cannot dereference pointer without known pointee type".to_owned(),
                })?;
                let c_ty = types.c_type(pointee);
                expr = format!("(*(({c_ty} *)({expr})))");
                cur_ty = Some(pointee);
            }
        }
    }

    Ok(expr)
}
