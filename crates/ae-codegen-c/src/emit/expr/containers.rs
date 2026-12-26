//! Container (map, vector, slice, token cursor) operand resolution for C emission.

use std::collections::BTreeMap;

use ae_mir::{Body, Operand, Place};
use ae_ty::{DefId, IntTy, TyKind};

use crate::CodegenError;
use crate::types::ModuleTypes;

use super::place::emit_place;

/// The C family carrying a map with this interned key/value pair: a string
/// key uses `ae_map`/`ae_maps`, an i64 key uses `ae_imap`/`ae_imaps`; a string
/// value selects the string family, both scalar widths share the scalar header
/// (the pure runtime stores scalar values as 64-bit bits).
pub(in super::super) fn map_family(types: &ModuleTypes, id: usize) -> &'static str {
    match types.map_types(id) {
        Some((TyKind::String, TyKind::String)) => "ae_maps",
        Some((TyKind::String, TyKind::Int(IntTy::I64) | TyKind::Float(_))) => "ae_map",
        Some((TyKind::Int(_), TyKind::Float(_))) => "ae_imapf",
        Some((TyKind::Int(_), TyKind::String)) => "ae_imaps",
        Some((TyKind::Int(_), TyKind::Int(IntTy::I64))) => "ae_imap",
        Some(_) => "ae_gmap",
        None => "ae_map",
    }
}

/// The interned map id behind a map operand (a value place or a borrow-typed
/// local), for the call sites that only need the family.
pub(in super::super) fn map_id_of(
    body: &Body,
    types: &ModuleTypes,
    op: &Operand,
) -> Result<usize, CodegenError> {
    match types.infer_operand_ty(body, op) {
        Some(TyKind::MapOf(id) | TyKind::MapRef(id)) => Ok(id),
        other => Err(CodegenError::UnsupportedType {
            body_name: body.name.clone(),
            detail: format!("expected a map operand, found {other:?}"),
        }),
    }
}

/// Resolves the vector behind an operand: the C expression that points at its
/// header (`ae_vec *`) and its element type.
pub(in super::super) fn vector_operand(
    body: &Body,
    op: &Operand,
    types: &ModuleTypes,
    _def_map: &BTreeMap<DefId, String>,
) -> Result<(String, TyKind), CodegenError> {
    let place = match op {
        Operand::Copy(place) | Operand::Move(place) => place,
        Operand::Constant(c) => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("vector operand cannot be a constant {:?}", c.value),
            });
        }
    };
    let vec_ty = types.infer_place_ty(body, place).ok_or_else(|| {
        CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: "vector operand has no inferable type".to_owned(),
        }
    })?;
    let (id, borrowed) = match vec_ty {
        TyKind::Vector(id) => (id, false),
        TyKind::VectorRef(id) => (id, true),
        other => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("expected a vector operand, found {other:?}"),
            });
        }
    };
    let elem = types.vector_elem(id).ok_or_else(|| CodegenError::UnsupportedFeature {
        body_name: body.name.clone(),
        detail: format!("vector element type for id {id} is not carried on the body"),
    })?;
    if !types.elem_supported(elem) {
        return Err(CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("vector elements of {elem:?} are not supported by the pure C backend yet"),
        });
    }
    let expr = emit_place(body, place, types, Some(vec_ty))?;
    let ptr = if borrowed { expr } else { format!("(&{expr})") };
    Ok((ptr, elem))
}

/// Builds an `ae_slice` view over a place that holds a vector, an array, or
/// another slice, with the element type. The storage stays with the source.
pub(in super::super) fn slice_view_of_place(
    body: &Body,
    place: &Place,
    types: &ModuleTypes,
) -> Result<(String, TyKind), CodegenError> {
    let ty = types.infer_place_ty(body, place).ok_or_else(|| {
        CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: "slice source has no inferable type".to_owned(),
        }
    })?;
    let expr = emit_place(body, place, types, Some(ty))?;
    let (view, elem) = match ty {
        TyKind::Vector(id) | TyKind::VectorRef(id) => {
            let elem = types.vector_elem(id).ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("vector element type for id {id} is not carried on the body"),
            })?;
            let c_elem = types.c_type(elem);
            let arrow = if matches!(ty, TyKind::VectorRef(_)) { "->" } else { "." };
            (
                format!(
                    "ae_slice_view({expr}{arrow}data, {expr}{arrow}len, (int64_t)sizeof({c_elem}))"
                ),
                elem,
            )
        }
        TyKind::ArrayOf(elem_id, len) => {
            let elem = types
                .arrays
                .get(&(elem_id, len))
                .and_then(|t| *t)
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("array element type for ({elem_id}, {len}) is not known"),
                })?;
            let c_elem = types.c_type(elem);
            (
                format!("ae_slice_view({expr}.data, (int64_t){len}, (int64_t)sizeof({c_elem}))"),
                elem,
            )
        }
        TyKind::Slice(id) | TyKind::SliceMut(id) => {
            let elem = types.slice_elem(id).ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("slice element type for id {id} is not carried on the body"),
            })?;
            (expr, elem)
        }
        other => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("slice source type {other:?} is not supported yet"),
            });
        }
    };
    Ok((view, elem))
}

/// Resolves the slice behind an operand: the C expression naming the view
/// and its element type.
pub(in super::super) fn slice_operand(
    body: &Body,
    op: &Operand,
    types: &ModuleTypes,
    _def_map: &BTreeMap<DefId, String>,
) -> Result<(String, TyKind), CodegenError> {
    let place = match op {
        Operand::Copy(place) | Operand::Move(place) => place,
        Operand::Constant(c) => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("slice operand cannot be a constant {:?}", c.value),
            });
        }
    };
    slice_view_of_place(body, place, types)
}

/// Resolves the token cursor behind an operand.
pub(in super::super) fn cursor_operand(
    body: &Body,
    op: &Operand,
    types: &ModuleTypes,
    _def_map: &BTreeMap<DefId, String>,
) -> Result<String, CodegenError> {
    let place = match op {
        Operand::Copy(place) | Operand::Move(place) => place,
        Operand::Constant(c) => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("token cursor cannot be a constant {:?}", c.value),
            });
        }
    };
    match types.infer_place_ty(body, place) {
        Some(TyKind::Tokens) => emit_place(body, place, types, Some(TyKind::Tokens)),
        other => Err(CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("expected a token cursor operand, found {other:?}"),
        }),
    }
}

/// Resolves the map behind an operand: the map expression, its key type and
/// its value type.
pub(in super::super) fn map_operand(
    body: &Body,
    op: &Operand,
    types: &ModuleTypes,
    _def_map: &BTreeMap<DefId, String>,
) -> Result<(String, TyKind, TyKind), CodegenError> {
    let place = match op {
        Operand::Copy(place) | Operand::Move(place) => place,
        Operand::Constant(c) => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("map operand cannot be a constant {:?}", c.value),
            });
        }
    };
    let ty = types.infer_place_ty(body, place).ok_or_else(|| {
        CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: "map operand has no inferable type".to_owned(),
        }
    })?;
    let id = match ty {
        TyKind::MapOf(id) => id,
        // A borrow-typed local already is the `const ae_map *` (ADR-0245);
        // the map calls take it directly, no address-of.
        TyKind::MapRef(id) => {
            let expr = emit_place(body, place, types, Some(ty))?;
            let (key, value) = types.map_types(id).ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("map types for id {id} are not carried on the body"),
            })?;
            return Ok((expr, key, value));
        }
        other => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("expected a map operand, found {other:?}"),
            });
        }
    };
    let (key, value) = types.map_types(id).ok_or_else(|| CodegenError::UnsupportedFeature {
        body_name: body.name.clone(),
        detail: format!("map types for id {id} are not carried on the body"),
    })?;
    // The receiver travels as the final C argument: a value place takes the
    // address here, a borrow-typed place already is the pointer (ADR-0245).
    let expr = emit_place(body, place, types, Some(ty))?;
    Ok((format!("&{expr}"), key, value))
}
