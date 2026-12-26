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
use super::loans::{LoanTable, transfer_reaching_stmt, transfer_reaching_term};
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

    if info.fields.is_empty() && !info.has_deref && !info.has_index && tree.is_partially_moved() {
        errors.push(BorrowError {
            location: loc,
            kind: BorrowErrorKind::PartialMove {
                place: place.clone(),
            },
        });
        return;
    }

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
    check_place_loan_conflicts_in(None, place, access, loc, active_loans, loans, errors);
}

fn check_place_loan_conflicts_in(
    body: Option<&Body>,
    place: &Place,
    access: AccessKind,
    loc: Location,
    active_loans: &BTreeSet<usize>,
    loans: &LoanTable,
    errors: &mut Vec<BorrowError>,
) {
    let mut candidates = active_loans.clone();
    if matches!(access, AccessKind::Borrow(BorrowKind::Mut))
        && let Some(body) = body
        && let Some(line) = location_line(body, loc)
    {
        for loan in &loans.loans {
            if loan.issued_at == loc {
                continue;
            }
            if loan.issued_at.block == loc.block
                && loan.issued_at.statement_index > loc.statement_index
            {
                continue;
            }
            if location_line(body, loan.issued_at) == Some(line) {
                candidates.insert(loan.id);
            }
        }
    }
    for &loan_id in &candidates {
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

fn check_moved_vector_operand(
    op: &Operand,
    loc: Location,
    moved_elems: &super::elems::MovedElems,
    errors: &mut Vec<BorrowError>,
) {
    if let Operand::Move(place) = op
        && place.projection.is_empty()
        && moved_elems
            .get(&place.local.0)
            .is_some_and(|taken| !taken.is_empty())
    {
        errors.push(BorrowError {
            location: loc,
            kind: BorrowErrorKind::PartialMove {
                place: place.clone(),
            },
        });
    }
}

fn check_operand_init(
    op: &Operand,
    loc: Location,
    init_state: &[LocalInitTree],
    errors: &mut Vec<BorrowError>,
) {
    match op {
        Operand::Copy(place) | Operand::Move(place) => {
            check_place_init(place, loc, init_state, errors);
        }
        Operand::Constant(_) => {}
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

fn location_line(body: &Body, loc: Location) -> Option<usize> {
    let block = body.basic_blocks.get(loc.block.index())?;
    if loc.statement_index < block.statements.len() {
        block.statements[loc.statement_index]
            .span
            .as_ref()
            .map(|span| span.line)
    } else {
        block
            .terminator
            .as_ref()
            .and_then(|term| term.span.as_ref().map(|span| span.line))
    }
}

fn check_rvalue(
    body: &Body,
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
            check_place_loan_conflicts_in(
                Some(body),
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
    // A whole-local write initializes the destination, including the first
    // assignment and a call result. A projected write reinitializes a field
    // or element, so only the base local has to still be live.
    if !place.projection.is_empty() {
        check_write_base_init(place.local, loc, init_state, errors);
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

fn check_write_base_init(
    local: LocalId,
    loc: Location,
    init_state: &[LocalInitTree],
    errors: &mut Vec<BorrowError>,
) {
    let Some(tree) = init_state.get(local.index()) else {
        return;
    };
    let place = Place::from_local(local);
    match tree.get_path(&[]) {
        PathInitState::Init | PathInitState::MaybeInit => {}
        PathInitState::Uninit => errors.push(BorrowError {
            location: loc,
            kind: BorrowErrorKind::UseOfUninitialized { place },
        }),
        PathInitState::Moved => errors.push(BorrowError {
            location: loc,
            kind: BorrowErrorKind::UseOfMoved { place },
        }),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check_and_step_statement(
    body: &Body,
    kind: &StatementKind,
    loc: Location,
    loans: &LoanTable,
    live_before: &BTreeSet<LocalId>,
    init_state: &mut [LocalInitTree],
    reaching_state: &mut [BTreeSet<usize>],
    moved_elems: &mut super::elems::MovedElems,
    errors: &mut Vec<BorrowError>,
) {
    let active = active_loans_at(live_before, reaching_state);

    match kind {
        StatementKind::Assign(dest, rvalue) => {
            check_rvalue(body, rvalue, loc, &active, loans, init_state, errors);
            if let Rvalue::Use(op) = rvalue {
                check_moved_vector_operand(op, loc, moved_elems, errors);
            }
            check_write_place(dest, loc, &active, loans, init_state, errors);
            if dest.projection.is_empty() {
                moved_elems.remove(&dest.local.0);
            }
        }
        StatementKind::SetDiscriminant { place, .. } => {
            check_write_place(place, loc, &active, loans, init_state, errors);
        }
        StatementKind::Drop(place) => {
            check_place_indices_access(place, loc, &active, loans, init_state, errors);
            check_place_loan_conflicts(place, AccessKind::Move, loc, &active, loans, errors);
            check_unjoined_spawn(body, place, loc, reaching_state, loans, errors);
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
    moved_elems: &mut super::elems::MovedElems,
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
            if let Operand::Move(place) = func {
                super::init::apply_move_place(place, init_state);
            }
            let slice_source = intrinsic_name(body, func)
                .is_some_and(|name| matches!(name, "slice_of" | "slice_range"));
            for (index, arg) in args.iter().enumerate() {
                if slice_source && index == 0 {
                    check_operand_init(arg, loc, init_state, errors);
                } else {
                    check_operand(arg, loc, &active, loans, init_state, errors);
                }
                check_moved_vector_operand(arg, loc, moved_elems, errors);
                if let Operand::Move(place) = arg {
                    super::init::apply_move_place(place, init_state);
                }
            }
            check_mutating_container_call(body, func, args, loc, &active, loans, errors);
            check_slice_borrow_call(body, func, args, destination, loc, &active, loans, errors);
            check_duplicate_mut_ref_args(body, args, loc, errors);
            if target.is_some() {
                check_write_place(destination, loc, &active, loans, init_state, errors);
            }
            super::elems::check_element_term(body, kind, loc, moved_elems, errors);
        }
        TerminatorKind::Drop { place, .. } => {
            check_place_indices_access(place, loc, &active, loans, init_state, errors);
            check_place_loan_conflicts(place, AccessKind::Move, loc, &active, loans, errors);
            check_unjoined_spawn(body, place, loc, reaching_state, loans, errors);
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
    transfer_reaching_term(body, kind, loc, loans, reaching_state);
}

fn check_mutating_container_call(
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

fn check_duplicate_mut_ref_args(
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
                    loan: super::Loan {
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
fn check_slice_borrow_call(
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

fn mutating_container_intrinsic(name: &str) -> bool {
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

fn intrinsic_name<'a>(body: &'a Body, func: &Operand) -> Option<&'a str> {
    match func {
        Operand::Constant(constant) => match constant.value {
            crate::ir::ConstValue::FnDef(def) => body.meta.intrinsics.get(&def).map(String::as_str),
            _ => None,
        },
        _ => None,
    }
}

fn operand_place(op: &Operand) -> Option<&Place> {
    match op {
        Operand::Copy(place) | Operand::Move(place) => Some(place),
        Operand::Constant(_) => None,
    }
}

fn check_unjoined_spawn(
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
