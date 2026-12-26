use super::*;

pub(super) fn check_mutating_container_call(
    body: &Body,
    func: &Operand,
    args: &[Operand],
    loc: Location,
    active: &BTreeSet<usize>,
    loans: &LoanTable,
    errors: &mut Vec<BorrowError>,
) {
    let Some(name) = intrinsic_name(body, func) else {
        return;
    };
    if !mutating_container_intrinsic(name) {
        return;
    }
    let Some(place) = args.first().and_then(operand_place) else {
        return;
    };
    check_place_loan_conflicts(place, AccessKind::Write, loc, active, loans, errors);
}

pub(super) fn check_duplicate_mut_ref_args(
    body: &Body,
    args: &[Operand],
    loc: Location,
    errors: &mut Vec<BorrowError>,
) {
    let mut seen = BTreeSet::new();
    for arg in args {
        let Some(place) = operand_place(arg) else {
            continue;
        };
        if !place.projection.is_empty() {
            continue;
        }
        let is_mut_ref = body.local_decl(place.local).is_some_and(|decl| {
            matches!(
                decl.ty,
                TyKind::StructMut(_) | TyKind::SliceMut(_) | TyKind::PtrMut(_)
            )
        });
        if !is_mut_ref {
            continue;
        }
        if !seen.insert(place.local) {
            errors.push(BorrowError {
                location: loc,
                kind: BorrowErrorKind::BorrowConflict {
                    access: AccessKind::Borrow(BorrowKind::Mut),
                    place: place.clone(),
                    loan: super::super::Loan {
                        id: 0,
                        kind: BorrowKind::Mut,
                        place: place.clone(),
                        issued_at: loc,
                    },
                },
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check_slice_borrow_call(
    body: &Body,
    func: &Operand,
    args: &[Operand],
    destination: &Place,
    loc: Location,
    active: &BTreeSet<usize>,
    loans: &LoanTable,
    errors: &mut Vec<BorrowError>,
) {
    let Some(name) = intrinsic_name(body, func) else {
        return;
    };
    if !matches!(name, "slice_of" | "slice_range") {
        return;
    }
    let Some(place) = args.first().and_then(operand_place) else {
        return;
    };
    let kind = if body
        .local_decl(destination.local)
        .is_some_and(|decl| matches!(decl.ty, TyKind::SliceMut(_)))
    {
        BorrowKind::Mut
    } else {
        BorrowKind::Shared
    };
    check_place_loan_conflicts_in(
        Some(body),
        place,
        AccessKind::Borrow(kind),
        loc,
        active,
        loans,
        errors,
    );
}

pub(super) fn mutating_container_intrinsic(name: &str) -> bool {
    matches!(
        name,
        "vec_push"
            | "vec_pop"
            | "vec_store"
            | "slice_store"
            | "vec_insert"
            | "vec_remove_at"
            | "vec_take_elem"
            | "sort"
            | "sort_strings"
            | "sort_field"
            | "reverse"
            | "reverse_strings"
            | "reverse_field"
            | "swap"
            | "swap_strings"
            | "map_put"
            | "map_remove"
            | "map_inc"
    )
}

pub(super) fn intrinsic_name<'a>(body: &'a Body, func: &Operand) -> Option<&'a str> {
    match func {
        Operand::Constant(constant) => match constant.value {
            crate::ir::ConstValue::FnDef(def) => body.meta.intrinsics.get(&def).map(String::as_str),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn operand_place(op: &Operand) -> Option<&Place> {
    match op {
        Operand::Copy(place) | Operand::Move(place) => Some(place),
        Operand::Constant(_) => None,
    }
}

pub(super) fn check_unjoined_spawn(
    body: &Body,
    place: &Place,
    loc: Location,
    reaching_state: &[BTreeSet<usize>],
    loans: &LoanTable,
    errors: &mut Vec<BorrowError>,
) {
    if !place.projection.is_empty() {
        return;
    }
    let is_handle = body
        .local_decl(place.local)
        .is_some_and(|decl| matches!(decl.ty, TyKind::Thread(_)));
    if !is_handle {
        return;
    }
    let Some(held) = reaching_state.get(place.local.index()) else {
        return;
    };
    for &loan_id in held {
        if loans.from_local_storage.get(loan_id).copied().unwrap_or(false)
            && let Some(loan) = loans.loans.get(loan_id)
        {
            errors.push(BorrowError {
                location: loc,
                kind: BorrowErrorKind::UnjoinedSpawn {
                    handle: place.clone(),
                    loan: loan.clone(),
                },
            });
        }
    }
}
