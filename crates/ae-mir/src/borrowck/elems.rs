//! Constant-index element-move tracking for vector `take` / `index` calls.

use std::collections::{BTreeMap, BTreeSet};

use crate::ir::{Body, ConstValue, Operand, TerminatorKind};

use super::{BorrowError, BorrowErrorKind, Location};

pub(super) type MovedElems = BTreeMap<u32, BTreeSet<i128>>;

pub(super) fn check_element_term(
    body: &Body,
    kind: &TerminatorKind,
    loc: Location,
    moved: &mut MovedElems,
    errors: &mut Vec<BorrowError>,
) {
    let TerminatorKind::Call { func, args, .. } = kind else {
        return;
    };
    let Some(name) = intrinsic_name(body, func) else {
        return;
    };
    let Some(vec_local) = args.first().and_then(operand_local) else {
        return;
    };
    let Some(index) = args.get(1).and_then(const_index) else {
        if name == "vec_take_elem" {
            let taken = moved.entry(vec_local).or_default();
            if !taken.is_empty() {
                errors.push(BorrowError {
                    location: loc,
                    kind: BorrowErrorKind::UseOfMoved {
                        place: crate::ir::Place::from_local(crate::ir::LocalId(vec_local)),
                    },
                });
            }
            taken.insert(i128::MIN);
        }
        return;
    };
    match name {
        "vec_take_elem" => {
            let taken = moved.entry(vec_local).or_default();
            if taken.contains(&index) || taken.contains(&i128::MIN) {
                errors.push(BorrowError {
                    location: loc,
                    kind: BorrowErrorKind::UseOfMoved {
                        place: crate::ir::Place::from_local(crate::ir::LocalId(vec_local)),
                    },
                });
            }
            taken.insert(index);
        }
        "vec_index" | "vec_index_of" | "str_vec_index" => {
            let taken = moved.get(&vec_local);
            if taken.is_some_and(|set| set.contains(&index) || set.contains(&i128::MIN)) {
                errors.push(BorrowError {
                    location: loc,
                    kind: BorrowErrorKind::UseOfMoved {
                        place: crate::ir::Place::from_local(crate::ir::LocalId(vec_local)),
                    },
                });
            }
        }
        _ => {}
    }
}

fn intrinsic_name<'a>(body: &'a Body, func: &Operand) -> Option<&'a str> {
    match func {
        Operand::Constant(constant) => match constant.value {
            ConstValue::FnDef(def) => body.meta.intrinsics.get(&def).map(String::as_str),
            _ => None,
        },
        _ => None,
    }
}

fn operand_local(op: &Operand) -> Option<u32> {
    match op {
        Operand::Copy(place) | Operand::Move(place) if place.projection.is_empty() => {
            Some(place.local.0)
        }
        _ => None,
    }
}

fn const_index(op: &Operand) -> Option<i128> {
    match op {
        Operand::Constant(constant) => match constant.value {
            ConstValue::Int(value) => Some(value),
            _ => None,
        },
        _ => None,
    }
}
