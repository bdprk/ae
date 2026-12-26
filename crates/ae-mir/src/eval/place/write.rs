use super::*;

pub(in super::super) fn write_place(
    block: BasicBlockId,
    place: &Place,
    value: MirValue,
    slots: &mut [LocalSlot],
) -> Result<(), MirEvalError> {
    if place.projection.is_empty() {
        let value = match value {
            MirValue::Tokens(_) => value.copied(),
            other => other,
        };
        if let LocalSlot::Init(MirValue::Owner(cell)) = &slots[place.local.index()] {
            *cell.borrow_mut() = value;
            return Ok(());
        }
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

    if let LocalSlot::Init(MirValue::Alias(cell) | MirValue::Owner(cell)) =
        &slots[place.local.index()]
    {
        let cell = cell.clone();
        let mut inner = cell.borrow_mut();
        return write_into_value(block, &mut inner, &place.projection, &mut idx_iter, value);
    }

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
                match cur {
                    MirValue::Array(elems) => {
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
                    MirValue::Vector(_) => {
                        return Err(MirEvalError::UnsupportedFeature {
                            block,
                            detail: "writing a vector element through a place is not supported; use vec_store".to_string(),
                        });
                    }
                    _ => {
                        return Err(MirEvalError::InvalidProjection {
                            block,
                            detail: "cannot index non-array value".to_string(),
                        });
                    }
                }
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
                if let MirValue::Alias(cell) = cur {
                    *cell.borrow_mut() = value;
                    return Ok(());
                }
                if let MirValue::Ptr { buf, index } = cur {
                    let mut elems = buf.borrow_mut();
                    if *index >= elems.len() {
                        return Err(MirEvalError::InvalidProjection {
                            block,
                            detail: format!("pointer index {index} out of bounds"),
                        });
                    }
                    elems[*index] = value;
                    return Ok(());
                }
            }
        }
    }

    *cur = value;
    Ok(())
}

pub(super) fn write_into_value(
    block: BasicBlockId,
    cur: &mut MirValue,
    projection: &[ProjectionElem],
    idx_iter: &mut impl Iterator<Item = i128>,
    value: MirValue,
) -> Result<(), MirEvalError> {
    if let MirValue::Alias(cell) | MirValue::Owner(cell) = cur {
        let cell = cell.clone();
        return write_into_value(block, &mut cell.borrow_mut(), projection, idx_iter, value);
    }
    if projection.is_empty() {
        *cur = value;
        return Ok(());
    }
    let (elem, rest) = projection.split_first().expect("non-empty projection");
    match elem {
        ProjectionElem::Deref => match cur {
            MirValue::Alias(cell) | MirValue::Owner(cell) => {
                let cell = cell.clone();
                let mut inner = cell.borrow_mut();
                write_into_value(block, &mut inner, rest, idx_iter, value)
            }
            MirValue::Ptr { buf, index } => {
                let buf = buf.clone();
                let mut slots = buf.borrow_mut();
                if *index >= slots.len() {
                    return Err(MirEvalError::InvalidProjection {
                        block,
                        detail: format!("pointer index {index} out of bounds"),
                    });
                }
                write_into_value(block, &mut slots[*index], rest, idx_iter, value)
            }
            other => write_into_value(block, other, rest, idx_iter, value),
        },
        ProjectionElem::Field(idx) => {
            let field = match cur {
                MirValue::Tuple(fields)
                | MirValue::Array(fields)
                | MirValue::Aggregate { fields, .. }
                | MirValue::Enum { fields, .. } => fields.get_mut(*idx).ok_or_else(|| {
                    MirEvalError::InvalidProjection {
                        block,
                        detail: format!("field index {idx} out of bounds"),
                    }
                })?,
                other => {
                    return Err(MirEvalError::InvalidProjection {
                        block,
                        detail: format!("cannot project field {idx} on {other:?}"),
                    });
                }
            };
            write_into_value(block, field, rest, idx_iter, value)
        }
        ProjectionElem::Index(_) => {
            let idx = idx_iter.next().expect("resolved index");
            match cur {
                MirValue::Array(elems) => {
                    let len = elems.len();
                    if idx < 0 || (idx as usize) >= len {
                        return Err(MirEvalError::IndexOutOfBounds {
                            block,
                            index: idx,
                            len,
                        });
                    }
                    write_into_value(block, &mut elems[idx as usize], rest, idx_iter, value)
                }
                MirValue::Vector(elems) => {
                    let mut elems = elems.borrow_mut();
                    let len = elems.len();
                    if idx < 0 || (idx as usize) >= len {
                        return Err(MirEvalError::IndexOutOfBounds {
                            block,
                            index: idx,
                            len,
                        });
                    }
                    write_into_value(block, &mut elems[idx as usize], rest, idx_iter, value)
                }
                MirValue::Slice { buf, start, len } => {
                    if idx < 0 || (idx as usize) >= *len {
                        return Err(MirEvalError::IndexOutOfBounds {
                            block,
                            index: idx,
                            len: *len,
                        });
                    }
                    let mut elems = buf.borrow_mut();
                    write_into_value(
                        block,
                        &mut elems[*start + idx as usize],
                        rest,
                        idx_iter,
                        value,
                    )
                }
                other => Err(MirEvalError::InvalidProjection {
                    block,
                    detail: format!("cannot index non-array value {other:?}"),
                }),
            }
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
                write_into_value(block, cur, rest, idx_iter, value)
            } else {
                Err(MirEvalError::InvalidProjection {
                    block,
                    detail: "cannot downcast non-enum value".to_string(),
                })
            }
        }
    }
}
