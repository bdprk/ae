//! Place reading, writing, and dropping for the pure MIR evaluator.

use crate::ir::{BasicBlockId, LocalId, Place, ProjectionElem};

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
        write_place(block, place, MirValue::Unit, slots)
    }
}

pub(super) fn read_place(
    block: BasicBlockId,
    place: &Place,
    slots: &[LocalSlot],
) -> Result<MirValue, MirEvalError> {
    let mut owned = match &slots[place.local.index()] {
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
        LocalSlot::Init(val) => val.clone(),
    };

    if place.projection.is_empty() {
        return Ok(match owned {
            MirValue::Owner(cell) => cell.borrow().peel(),
            other => other,
        });
    }

    for elem in &place.projection {
        owned = project_read(block, owned, elem, slots)?;
    }

    Ok(match owned {
        MirValue::Owner(cell) => cell.borrow().peel(),
        other => other,
    })
}

pub(super) fn take_ref(
    block: BasicBlockId,
    place: &Place,
    slots: &mut [LocalSlot],
) -> Result<MirValue, MirEvalError> {
    if place.projection.is_empty() {
        let slot = &mut slots[place.local.index()];
        match slot {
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
            LocalSlot::Init(MirValue::Alias(cell) | MirValue::Owner(cell)) => {
                return Ok(MirValue::Alias(cell.clone()));
            }
            LocalSlot::Init(val) => {
                let cell = std::rc::Rc::new(std::cell::RefCell::new(val.clone()));
                *val = MirValue::Owner(cell.clone());
                return Ok(MirValue::Alias(cell));
            }
        }
    }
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
    let root = ensure_owner(block, place.local, slots)?;
    let mut idx_iter = resolved_indices.into_iter();
    alias_in_value(block, &mut root.borrow_mut(), &place.projection, &mut idx_iter)
}

fn ensure_owner(
    block: BasicBlockId,
    local: LocalId,
    slots: &mut [LocalSlot],
) -> Result<std::rc::Rc<std::cell::RefCell<MirValue>>, MirEvalError> {
    match &mut slots[local.index()] {
        LocalSlot::Uninit => Err(MirEvalError::UninitializedRead { block, local }),
        LocalSlot::Moved => Err(MirEvalError::UseAfterMove { block, local }),
        LocalSlot::Init(MirValue::Alias(cell) | MirValue::Owner(cell)) => Ok(cell.clone()),
        LocalSlot::Init(val) => {
            let cell = std::rc::Rc::new(std::cell::RefCell::new(val.clone()));
            *val = MirValue::Owner(cell.clone());
            Ok(cell)
        }
    }
}

fn alias_in_value(
    block: BasicBlockId,
    cur: &mut MirValue,
    projection: &[ProjectionElem],
    idx_iter: &mut impl Iterator<Item = i128>,
) -> Result<MirValue, MirEvalError> {
    if projection.is_empty() {
        return Ok(wrap_alias(cur));
    }
    match cur {
        MirValue::Alias(cell) | MirValue::Owner(cell) => {
            let cell = cell.clone();
            return alias_in_value(block, &mut cell.borrow_mut(), projection, idx_iter);
        }
        _ => {}
    }
    let (elem, rest) = projection.split_first().expect("non-empty projection");
    match elem {
        ProjectionElem::Deref => alias_in_value(block, cur, rest, idx_iter),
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
            alias_in_value(block, field, rest, idx_iter)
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
                    alias_in_value(block, &mut elems[idx as usize], rest, idx_iter)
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
                    alias_in_value(block, &mut elems[idx as usize], rest, idx_iter)
                }
                MirValue::Slice { buf, start, len } => {
                    let mut elems = buf.borrow_mut();
                    let at = *start + idx as usize;
                    if idx < 0 || (idx as usize) >= *len || at >= elems.len() {
                        return Err(MirEvalError::IndexOutOfBounds {
                            block,
                            index: idx,
                            len: *len,
                        });
                    }
                    alias_in_value(block, &mut elems[at], rest, idx_iter)
                }
                other => Err(MirEvalError::InvalidProjection {
                    block,
                    detail: format!("cannot index non-array value {other:?}"),
                }),
            }
        }
        ProjectionElem::Downcast(_) => alias_in_value(block, cur, rest, idx_iter),
    }
}

fn wrap_alias(cur: &mut MirValue) -> MirValue {
    match cur {
        MirValue::Alias(cell) | MirValue::Owner(cell) => MirValue::Alias(cell.clone()),
        other => {
            let cell = std::rc::Rc::new(std::cell::RefCell::new(other.clone()));
            *other = MirValue::Owner(cell.clone());
            MirValue::Alias(cell)
        }
    }
}

fn project_read(
    block: BasicBlockId,
    value: MirValue,
    elem: &ProjectionElem,
    slots: &[LocalSlot],
) -> Result<MirValue, MirEvalError> {
    let value = match value {
        MirValue::Alias(cell) | MirValue::Owner(cell)
            if !matches!(elem, ProjectionElem::Deref) =>
        {
            cell.borrow().clone()
        }
        other => other,
    };
    match elem {
        ProjectionElem::Field(idx) => match value {
            MirValue::Tuple(fields)
            | MirValue::Array(fields)
            | MirValue::Aggregate { fields, .. }
            | MirValue::Enum { fields, .. } => fields.get(*idx).cloned().ok_or_else(|| {
                MirEvalError::InvalidProjection {
                    block,
                    detail: format!("field index {idx} out of bounds"),
                }
            }),
            other => Err(MirEvalError::InvalidProjection {
                block,
                detail: format!("cannot project field {idx} on {other:?}"),
            }),
        },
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
            match value {
                MirValue::Array(elems) => index_elem(block, idx, &elems),
                MirValue::Vector(elems) => {
                    let mut elems = elems.borrow_mut();
                    if idx < 0 || (idx as usize) >= elems.len() {
                        return Err(MirEvalError::IndexOutOfBounds {
                            block,
                            index: idx,
                            len: elems.len(),
                        });
                    }
                    Ok(MirValue::borrow_view(&mut elems[idx as usize]))
                }
                MirValue::Slice { buf, start, len } => {
                    if idx < 0 || (idx as usize) >= len {
                        return Err(MirEvalError::IndexOutOfBounds {
                            block,
                            index: idx,
                            len,
                        });
                    }
                    let mut elems = buf.borrow_mut();
                    let at = start + idx as usize;
                    if at >= elems.len() {
                        return Err(MirEvalError::IndexOutOfBounds {
                            block,
                            index: idx,
                            len,
                        });
                    }
                    Ok(MirValue::borrow_view(&mut elems[at]))
                }
                other => Err(MirEvalError::InvalidProjection {
                    block,
                    detail: format!("cannot index non-array value {other:?}"),
                }),
            }
        }
        ProjectionElem::Downcast(expected_variant) => {
            if let MirValue::Enum { variant, .. } = &value {
                if variant != expected_variant {
                    return Err(MirEvalError::InvalidProjection {
                        block,
                        detail: format!(
                            "downcast expected variant {expected_variant}, found {variant}"
                        ),
                    });
                }
                Ok(value)
            } else {
                Err(MirEvalError::InvalidProjection {
                    block,
                    detail: "cannot downcast non-enum value".to_string(),
                })
            }
        }
        ProjectionElem::Deref => match value {
            MirValue::Alias(cell) | MirValue::Owner(cell) => Ok(cell.borrow().clone()),
            MirValue::Ptr { buf, index } => buf.borrow().get(index).cloned().ok_or_else(|| {
                MirEvalError::InvalidProjection {
                    block,
                    detail: format!("pointer index {index} out of bounds"),
                }
            }),
            other => Ok(other),
        },
    }
}

fn index_elem(block: BasicBlockId, idx: i128, elems: &[MirValue]) -> Result<MirValue, MirEvalError> {
    if idx < 0 || (idx as usize) >= elems.len() {
        return Err(MirEvalError::IndexOutOfBounds {
            block,
            index: idx,
            len: elems.len(),
        });
    }
    Ok(elems[idx as usize].clone())
}

pub(super) fn write_place(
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

fn write_into_value(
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
