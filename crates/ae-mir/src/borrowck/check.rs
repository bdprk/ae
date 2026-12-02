//! Conflict and initialization checking at each program point.

use std::collections::BTreeSet;

use ae_ty::TyKind;

use crate::ir::{
    AssertMessage, Body, BorrowKind, LocalId, Operand, Place, ProjectionElem, Rvalue,
    StatementKind, TerminatorKind,
};

use super::init::{
    LocalInitTree, PathInitState, extract_place_path, transfer_init_stmt, transfer_init_term,
};
use super::loans::{LoanTable, transfer_reaching_stmt};
use super::{AccessKind, BorrowError, BorrowErrorKind, Location};

fn active_loans_at(
    live_locals: &BTreeSet<LocalId>,
    reaching_state: &[BTreeSet<usize>],
) -> BTreeSet<usize> {
    let mut active = BTreeSet::new();
    for &local in live_locals {
        if let Some(loans) = reaching_state.get(local.index()) {
            active.extend(loans.iter().copied());
        }
    }
    active
}

/// Returns `true` if `loan_place` and `access_place` may refer to overlapping memory.
fn places_conflict(loan_place: &Place, access_place: &Place) -> bool {
    if loan_place.local != access_place.local {
        return false;
    }

    let mut i = 0;
    let p1 = &loan_place.projection;
    let p2 = &access_place.projection;

    while i < p1.len() && i < p2.len() {
        match (p1[i], p2[i]) {
            (ProjectionElem::Field(a), ProjectionElem::Field(b)) => {
                if a != b {
                    return false;
                }
                i += 1;
            }
            (ProjectionElem::Downcast(a), ProjectionElem::Downcast(b)) => {
                if a != b {
                    return false;
                }
                i += 1;
            }
            (ProjectionElem::Deref, ProjectionElem::Deref) => {
                i += 1;
            }
            (ProjectionElem::Index(_), _) | (_, ProjectionElem::Index(_)) => {
                return true;
            }
            _ => return true,
        }
    }

    true
}

fn access_conflicts_with_loan(access: AccessKind, loan_kind: BorrowKind) -> bool {
    match loan_kind {
        BorrowKind::Shared => matches!(
            access,
            AccessKind::Write | AccessKind::Move | AccessKind::Borrow(BorrowKind::Mut)
        ),
        BorrowKind::Mut => true,
    }
}

fn check_place_init(
    place: &Place,
    loc: Location,
    init_state: &[LocalInitTree],
    errors: &mut Vec<BorrowError>,
) {
    // Check any index locals used in projections.
    for elem in &place.projection {
        if let ProjectionElem::Index(idx_local) = elem {
            let idx_place = Place::from_local(*idx_local);
            check_place_init(&idx_place, loc, init_state, errors);
        }
    }

    let info = extract_place_path(place);
    let Some(tree) = init_state.get(place.local.index()) else {
        return;
    };

    let state = tree.get_path(&info.fields);
    match state {
        PathInitState::Init => {}
        PathInitState::Uninit => errors.push(BorrowError {
            location: loc,
            kind: BorrowErrorKind::UseOfUninitialized {
                place: place.clone(),
            },
        }),
        PathInitState::Moved => errors.push(BorrowError {
            location: loc,
            kind: BorrowErrorKind::UseOfMoved {
                place: place.clone(),
            },
        }),
        PathInitState::MaybeInit => errors.push(BorrowError {
            location: loc,
            kind: BorrowErrorKind::UseOfMaybeUninitialized {
                place: place.clone(),
            },
        }),
    }
}

fn check_place_loan_conflicts(
    place: &Place,
    access: AccessKind,
    loc: Location,
    active_loans: &BTreeSet<usize>,
    loans: &LoanTable,
    errors: &mut Vec<BorrowError>,
) {
    for &loan_id in active_loans {
        let Some(loan) = loans.loans.get(loan_id) else {
            continue;
        };
        if access_conflicts_with_loan(access, loan.kind) && places_conflict(&loan.place, place) {
            errors.push(BorrowError {
                location: loc,
                kind: BorrowErrorKind::BorrowConflict {
                    access,
                    place: place.clone(),
                    loan: loan.clone(),
                },
            });
        }
    }
}

fn check_place_indices_access(
    place: &Place,
    loc: Location,
    active_loans: &BTreeSet<usize>,
    loans: &LoanTable,
    init_state: &[LocalInitTree],
    errors: &mut Vec<BorrowError>,
) {
    for elem in &place.projection {
        if let ProjectionElem::Index(idx_local) = elem {
            let idx_place = Place::from_local(*idx_local);
            check_place_init(&idx_place, loc, init_state, errors);
            check_place_loan_conflicts(
                &idx_place,
                AccessKind::Read,
                loc,
                active_loans,
                loans,
                errors,
            );
        }
    }
}

fn check_operand(
    op: &Operand,
    loc: Location,
    active_loans: &BTreeSet<usize>,
    loans: &LoanTable,
    init_state: &[LocalInitTree],
    errors: &mut Vec<BorrowError>,
) {
    match op {
        Operand::Copy(place) => {
            check_place_init(place, loc, init_state, errors);
            check_place_indices_access(place, loc, active_loans, loans, init_state, errors);
            check_place_loan_conflicts(
                place,
                AccessKind::Read,
                loc,
                active_loans,
                loans,
                errors,
            );
        }
        Operand::Move(place) => {
            check_place_init(place, loc, init_state, errors);
            check_place_indices_access(place, loc, active_loans, loans, init_state, errors);
            check_place_loan_conflicts(
                place,
                AccessKind::Move,
                loc,
                active_loans,
                loans,
                errors,
            );
        }
        Operand::Constant(_) => {}
    }
}

fn check_rvalue(
    rvalue: &Rvalue,
    loc: Location,
    active_loans: &BTreeSet<usize>,
    loans: &LoanTable,
    init_state: &[LocalInitTree],
    errors: &mut Vec<BorrowError>,
) {
    match rvalue {
        Rvalue::Use(op) | Rvalue::UnaryOp(_, op) | Rvalue::Cast(_, op, _) => {
            check_operand(op, loc, active_loans, loans, init_state, errors);
        }
        Rvalue::BinaryOp(_, lhs, rhs) => {
            check_operand(lhs, loc, active_loans, loans, init_state, errors);
            check_operand(rhs, loc, active_loans, loans, init_state, errors);
        }
        Rvalue::Aggregate(_, ops) => {
            for op in ops {
                check_operand(op, loc, active_loans, loans, init_state, errors);
            }
        }
        Rvalue::Ref { borrow_kind, place } => {
            check_place_init(place, loc, init_state, errors);
            check_place_indices_access(place, loc, active_loans, loans, init_state, errors);
            check_place_loan_conflicts(
                place,
                AccessKind::Borrow(*borrow_kind),
                loc,
                active_loans,
                loans,
                errors,
            );
        }
        Rvalue::AddressOf(place) => {
            // A raw address takes no loan and may alias (ADR-0237); the
            // place still has to be initialized for the address to be usable.
            check_place_init(place, loc, init_state, errors);
            check_place_indices_access(place, loc, active_loans, loans, init_state, errors);
        }
        Rvalue::Len(place) | Rvalue::Discriminant(place) => {
            check_place_init(place, loc, init_state, errors);
            check_place_indices_access(place, loc, active_loans, loans, init_state, errors);
            check_place_loan_conflicts(
                place,
                AccessKind::Read,
                loc,
                active_loans,
                loans,
                errors,
            );
        }
    }
}

fn check_write_place(
    place: &Place,
    loc: Location,
    active_loans: &BTreeSet<usize>,
    loans: &LoanTable,
    init_state: &[LocalInitTree],
    errors: &mut Vec<BorrowError>,
) {
    check_place_indices_access(place, loc, active_loans, loans, init_state, errors);
    let info = extract_place_path(place);
    if info.has_deref || info.has_index {
        let base_place = Place::from_local(place.local);
        check_place_init(&base_place, loc, init_state, errors);
    }
    check_place_loan_conflicts(
        place,
        AccessKind::Write,
        loc,
        active_loans,
        loans,
        errors,
    );
}

pub(super) fn check_and_step_statement(
    kind: &StatementKind,
    loc: Location,
    loans: &LoanTable,
    live_before: &BTreeSet<LocalId>,
    init_state: &mut [LocalInitTree],
    reaching_state: &mut [BTreeSet<usize>],
    errors: &mut Vec<BorrowError>,
) {
    let active = active_loans_at(live_before, reaching_state);

    match kind {
        StatementKind::Assign(dest, rvalue) => {
            check_rvalue(rvalue, loc, &active, loans, init_state, errors);
            check_write_place(dest, loc, &active, loans, init_state, errors);
        }
        StatementKind::SetDiscriminant { place, .. } => {
            check_write_place(place, loc, &active, loans, init_state, errors);
        }
        StatementKind::Drop(place) => {
            check_place_indices_access(place, loc, &active, loans, init_state, errors);
            check_place_loan_conflicts(place, AccessKind::Move, loc, &active, loans, errors);
        }
        StatementKind::StorageLive(_) | StatementKind::StorageDead(_) | StatementKind::Nop => {}
    }

    transfer_init_stmt(kind, init_state);
    transfer_reaching_stmt(kind, loc, loans, reaching_state);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check_and_step_terminator(
    body: &Body,
    kind: &TerminatorKind,
    loc: Location,
    loans: &LoanTable,
    live_before: &BTreeSet<LocalId>,
    init_state: &mut [LocalInitTree],
    reaching_state: &mut [BTreeSet<usize>],
    errors: &mut Vec<BorrowError>,
) {
    let active = active_loans_at(live_before, reaching_state);

    match kind {
        TerminatorKind::SwitchInt { discr, .. } => {
            check_operand(discr, loc, &active, loans, init_state, errors);
        }
        TerminatorKind::Call {
            func,
            args,
            destination,
            target,
        } => {
            check_operand(func, loc, &active, loans, init_state, errors);
            for arg in args {
                check_operand(arg, loc, &active, loans, init_state, errors);
            }
            if target.is_some() {
                check_write_place(destination, loc, &active, loans, init_state, errors);
            }
        }
        TerminatorKind::Drop { place, .. } => {
            check_place_indices_access(place, loc, &active, loans, init_state, errors);
            check_place_loan_conflicts(place, AccessKind::Move, loc, &active, loans, errors);
        }
        TerminatorKind::Assert { cond, msg, .. } => {
            check_operand(cond, loc, &active, loans, init_state, errors);
            match msg {
                AssertMessage::BoundsCheck { len, index } => {
                    check_operand(len, loc, &active, loans, init_state, errors);
                    check_operand(index, loc, &active, loans, init_state, errors);
                }
                AssertMessage::DivisionByZero(op) | AssertMessage::RemainderByZero(op) => {
                    check_operand(op, loc, &active, loans, init_state, errors);
                }
                AssertMessage::Overflow(_, lhs, rhs) => {
                    check_operand(lhs, loc, &active, loans, init_state, errors);
                    check_operand(rhs, loc, &active, loans, init_state, errors);
                }
                AssertMessage::Custom(_) => {}
            }
        }
        TerminatorKind::Return => {
            if let Some(ret_decl) = body.local_decl(LocalId::RETURN_PLACE)
                && ret_decl.ty != TyKind::Unit
            {
                check_place_init(
                    &Place::from_local(LocalId::RETURN_PLACE),
                    loc,
                    init_state,
                    errors,
                );
            }
            if let Some(ret_loans) = reaching_state.get(LocalId::RETURN_PLACE.index()) {
                for &loan_id in ret_loans {
                    if loans.from_local_storage.get(loan_id).copied().unwrap_or(false)
                        && let Some(loan) = loans.loans.get(loan_id)
                    {
                        errors.push(BorrowError {
                            location: loc,
                            kind: BorrowErrorKind::EscapingReference {
                                local: LocalId::RETURN_PLACE,
                                loan: loan.clone(),
                            },
                        });
                    }
                }
            }
        }
        TerminatorKind::Goto { .. } | TerminatorKind::Unreachable => {}
    }

    transfer_init_term(kind, init_state);
}
