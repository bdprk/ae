//! Place reading, writing, and dropping for the pure MIR evaluator.

use crate::ir::{BasicBlockId, Place, ProjectionElem};

use super::{LocalSlot, MirEvalError, MirValue};

pub(super) fn drop_place(
    block: BasicBlockId,
    place: &Place,
    slots: &mut [LocalSlot],
) -> Result<(), MirEvalError> {
    if place.projection.is_empty() {
        slots[place.local.index()] = LocalSlot::Uninit;
        Ok(())
    } else {
        Err(MirEvalError::InvalidProjection {
            block,
            detail: "dropping a projected place is not supported".to_string(),
        })
    }
}

pub(super) fn read_place(
    block: BasicBlockId,
    place: &Place,
    slots: &[LocalSlot],
) -> Result<MirValue, MirEvalError> {
    let mut cur = match &slots[place.local.index()] {
        LocalSlot::Uninit => {
            return Err(MirEvalError::UninitializedRead {
                block,
                local: place.local,
            });
        }
        LocalSlot::Moved => {
            return Err(MirEvalError::UseAfterMove {
                block,
                local: place.local,
            });
        }
        LocalSlot::Init(val) => val,
    };

    for elem in &place.projection {
        match elem {
            ProjectionElem::Field(idx) => {
                cur = match cur {
                    MirValue::Tuple(fields)
                    | MirValue::Array(fields)
                    | MirValue::Aggregate { fields, .. }
                    | MirValue::Enum { fields, .. } => fields.get(*idx).ok_or_else(|| {
                        MirEvalError::InvalidProjection {
                            block,
                            detail: format!("field index {idx} out of bounds"),
                        }
                    })?,
                    _ => {
                        return Err(MirEvalError::InvalidProjection {
                            block,
                            detail: format!("cannot project field {idx} on {cur:?}"),
                        });
                    }
                };
            }
            ProjectionElem::Index(idx_local) => {
                let idx_val = read_place(block, &Place::from_local(*idx_local), slots)?;
                let MirValue::Int(idx, _) = idx_val else {
                    return Err(MirEvalError::TypeMismatch {
                        block,
                        detail: format!(
                            "index local _{} must be Int, found {idx_val:?}",
                            idx_local.0
                        ),
                    });
                };
                let MirValue::Array(elems) = cur else {
                    return Err(MirEvalError::InvalidProjection {
                        block,
                        detail: format!("cannot index non-array value {cur:?}"),
                    });
                };
                if idx < 0 || (idx as usize) >= elems.len() {
                    return Err(MirEvalError::IndexOutOfBounds {
                        block,
                        index: idx,
                        len: elems.len(),
                    });
                }
                cur = &elems[idx as usize];
            }
            ProjectionElem::Downcast(expected_variant) => {
                if let MirValue::Enum { variant, .. } = cur {
                    if variant != expected_variant {
                        return Err(MirEvalError::InvalidProjection {
                            block,
                            detail: format!(
                                "downcast expected variant {expected_variant}, found {variant}"
                            ),
                        });
                    }
                } else {
                    return Err(MirEvalError::InvalidProjection {
                        block,
                        detail: "cannot downcast non-enum value".to_string(),
                    });
                }
            }
            ProjectionElem::Deref => {
                return Err(MirEvalError::UnsupportedFeature {
                    block,
                    detail: "ProjectionElem::Deref is not supported in pure MIR eval".to_string(),
                });
            }
        }
    }

    Ok(cur.clone())
}

pub(super) fn write_place(
    block: BasicBlockId,
    place: &Place,
    value: MirValue,
    slots: &mut [LocalSlot],
) -> Result<(), MirEvalError> {
    if place.projection.is_empty() {
        slots[place.local.index()] = LocalSlot::Init(value);
        return Ok(());
    }

    // Resolve any index locals before mutably borrowing `slots`.
    let mut resolved_indices = Vec::new();
    for elem in &place.projection {
        if let ProjectionElem::Index(idx_local) = elem {
            let idx_val = read_place(block, &Place::from_local(*idx_local), slots)?;
            let MirValue::Int(idx, _) = idx_val else {
                return Err(MirEvalError::TypeMismatch {
                    block,
                    detail: format!("index local _{} must be Int", idx_local.0),
                });
            };
            resolved_indices.push(idx);
        }
    }
    let mut idx_iter = resolved_indices.into_iter();

    let mut cur = match &mut slots[place.local.index()] {
        LocalSlot::Uninit => {
            return Err(MirEvalError::UninitializedRead {
                block,
                local: place.local,
            });
        }
        LocalSlot::Moved => {
            return Err(MirEvalError::UseAfterMove {
                block,
                local: place.local,
            });
        }
        LocalSlot::Init(val) => val,
    };

    for elem in &place.projection {
        match elem {
            ProjectionElem::Field(idx) => {
                cur = match cur {
                    MirValue::Tuple(fields)
                    | MirValue::Array(fields)
                    | MirValue::Aggregate { fields, .. }
                    | MirValue::Enum { fields, .. } => fields.get_mut(*idx).ok_or_else(|| {
                        MirEvalError::InvalidProjection {
                            block,
                            detail: format!("field index {idx} out of bounds"),
                        }
                    })?,
                    _ => {
                        return Err(MirEvalError::InvalidProjection {
                            block,
                            detail: "cannot project field on primitive value".to_string(),
                        });
                    }
                };
            }
            ProjectionElem::Index(_) => {
                let idx = idx_iter.next().expect("resolved index");
                let MirValue::Array(elems) = cur else {
                    return Err(MirEvalError::InvalidProjection {
                        block,
                        detail: "cannot index non-array value".to_string(),
                    });
                };
                let len = elems.len();
                if idx < 0 || (idx as usize) >= len {
                    return Err(MirEvalError::IndexOutOfBounds {
                        block,
                        index: idx,
                        len,
                    });
                }
                cur = &mut elems[idx as usize];
            }
            ProjectionElem::Downcast(expected_variant) => {
                if let MirValue::Enum { variant, .. } = cur {
                    if *variant != *expected_variant {
                        return Err(MirEvalError::InvalidProjection {
                            block,
                            detail: format!(
                                "downcast expected variant {expected_variant}, found {variant}"
                            ),
                        });
                    }
                } else {
                    return Err(MirEvalError::InvalidProjection {
                        block,
                        detail: "cannot downcast non-enum value".to_string(),
                    });
                }
            }
            ProjectionElem::Deref => {
                return Err(MirEvalError::UnsupportedFeature {
                    block,
                    detail: "ProjectionElem::Deref is not supported in pure MIR eval".to_string(),
                });
            }
        }
    }

    *cur = value;
    Ok(())
}
