//! NLL loan collection and flow-sensitive reaching-loans dataflow.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::analysis::Cfg;
use ae_ty::TyKind;

use crate::ir::{
    BasicBlockId, Body, ConstValue, LocalKind, Operand, Place, ProjectionElem, Rvalue,
    StatementKind, TerminatorKind,
};

use super::{Loan, Location};

#[derive(Clone, Debug)]
pub(super) struct LoanTable {
    pub(super) loans: Vec<Loan>,
    /// Map from `Location` (of `Rvalue::Ref`) to `Loan::id`.
    pub(super) by_location: BTreeMap<Location, usize>,
    /// True if the loan originates from local storage in this body (not an input borrow).
    pub(super) from_local_storage: Vec<bool>,
}

pub(super) fn collect_loans(body: &Body, cfg: &Cfg) -> LoanTable {
    let mut loans = Vec::new();
    let mut by_location = BTreeMap::new();

    for (bb_idx, bb) in body.basic_blocks.iter().enumerate() {
        let bb_id = BasicBlockId(bb_idx as u32);
        if !cfg.is_reachable(bb_id) {
            continue;
        }
        for (stmt_idx, stmt) in bb.statements.iter().enumerate() {
            if let StatementKind::Assign(_, Rvalue::Ref { borrow_kind, place }) = &stmt.kind {
                let id = loans.len();
                let loc = Location::new(bb_id, stmt_idx);
                loans.push(Loan {
                    id,
                    kind: *borrow_kind,
                    place: place.clone(),
                    issued_at: loc,
                });
                by_location.insert(loc, id);
            }
            // A direct binding of a non-Copy enum payload is a loan of the
            // binding itself: the matched enum retains ownership of the
            // payload, so the arm may read the binding but never move it
            // out while the subject lives. Scalar and Copy-enum payloads
            // copy and stay movable; string/vector/struct payloads become
            // view types loaned elsewhere.
            if let StatementKind::Assign(dest, Rvalue::Use(Operand::Copy(src))) = &stmt.kind
                && src
                    .projection
                    .iter()
                    .any(|elem| matches!(elem, ProjectionElem::Downcast(_)))
                && let Some(decl) = body.local_decl(dest.local)
                && let TyKind::Enum(_, enum_id) = decl.ty
                && !body.meta.copy_enums.contains(&enum_id)
            {
                let id = loans.len();
                let loc = Location::new(bb_id, stmt_idx);
                loans.push(Loan {
                    id,
                    kind: crate::ir::BorrowKind::Shared,
                    place: dest.clone(),
                    issued_at: loc,
                });
                by_location.insert(loc, id);
            }
        }
        if let Some(term) = &bb.terminator
            && let TerminatorKind::Call {
                func,
                args,
                destination,
                ..
            } = &term.kind
            && let Some(name) = call_intrinsic_name(body, func)
            && (view_intrinsic(name) || slice_intrinsic(name) || index_view_intrinsic(name, body, destination))
            && let Some(place) = args.iter().find_map(operand_place)
        {
            let id = loans.len();
            let loc = Location::new(bb_id, bb.statements.len());
            let kind = if slice_intrinsic(name)
                && body
                    .local_decl(destination.local)
                    .is_some_and(|decl| matches!(decl.ty, TyKind::SliceMut(_)))
            {
                crate::ir::BorrowKind::Mut
            } else {
                crate::ir::BorrowKind::Shared
            };
            loans.push(Loan {
                id,
                kind,
                place: place.clone(),
                issued_at: loc,
            });
            by_location.insert(loc, id);
            let _ = destination;
        }
    }

    let from_local_storage = vec![true; loans.len()];
    let mut table = LoanTable {
        loans,
        by_location,
        from_local_storage,
    };

    // Determine which loans originate from input borrow parameters vs local storage.
    // A loan `&(*p)` originates from local storage iff `p` may hold any local-storage loan,
    // or `p` is not derived from an input parameter.
    let reaching = compute_reaching_loans(body, cfg, &table);
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..table.loans.len() {
            let loan = &table.loans[i];
            let starts_with_deref = matches!(
                loan.place.projection.first(),
                Some(ProjectionElem::Deref)
            );
            if !starts_with_deref {
                continue;
            }
            let base = loan.place.local;
            let is_arg = body
                .local_decl(base)
                .is_some_and(|d| d.kind == LocalKind::Arg);
            if is_arg {
                if table.from_local_storage[i] {
                    table.from_local_storage[i] = false;
                    changed = true;
                }
                continue;
            }

            // Non-arg local: check if any reaching loan on `base` at `loan.issued_at.block`
            // is from local storage, or if `base` holds no loans at all (e.g. uninit/raw).
            let block_reaching = reaching
                .get(loan.issued_at.block.index())
                .and_then(|v| v.get(base.index()));
            let holds_local = block_reaching
                .is_some_and(|set| set.iter().any(|&id| table.from_local_storage[id]));
            if !holds_local
                && block_reaching.is_some_and(|set| !set.is_empty())
                && table.from_local_storage[i]
            {
                table.from_local_storage[i] = false;
                changed = true;
            }
        }
    }

    table
}

pub(super) fn compute_reaching_loans(
    body: &Body,
    cfg: &Cfg,
    loans: &LoanTable,
) -> Vec<Vec<BTreeSet<usize>>> {
    let num_blocks = body.basic_blocks.len();
    let num_locals = body.locals.len();

    let mut entry_states = vec![vec![BTreeSet::new(); num_locals]; num_blocks];
    let mut exit_states = vec![vec![BTreeSet::new(); num_locals]; num_blocks];

    if num_blocks == 0 {
        return entry_states;
    }

    let mut initialized_block = vec![false; num_blocks];
    let mut worklist: VecDeque<BasicBlockId> = cfg.rpo.iter().copied().collect();
    let mut in_queue = vec![false; num_blocks];
    for &bb in &cfg.rpo {
        in_queue[bb.index()] = true;
    }

    while let Some(bb_id) = worklist.pop_front() {
        let idx = bb_id.index();
        in_queue[idx] = false;
        if !cfg.is_reachable(bb_id) {
            continue;
        }

        let mut new_entry = vec![BTreeSet::new(); num_locals];
        for &pred in cfg.predecessors(bb_id) {
            if !initialized_block[pred.index()] {
                continue;
            }
            if let Some(pred_exit) = exit_states.get(pred.index()) {
                for (acc, src) in new_entry.iter_mut().zip(pred_exit.iter()) {
                    acc.extend(src.iter().copied());
                }
            }
        }

        entry_states[idx] = new_entry.clone();
        let mut state = new_entry;
        if let Some(bb) = body.basic_blocks.get(idx) {
            for (stmt_idx, stmt) in bb.statements.iter().enumerate() {
                let loc = Location::new(bb_id, stmt_idx);
                transfer_reaching_stmt(&stmt.kind, loc, loans, &mut state);
            }
            if let Some(term) = &bb.terminator {
                let loc = Location::new(bb_id, bb.statements.len());
                transfer_reaching_term(body, &term.kind, loc, loans, &mut state);
            }
        }

        let changed = !initialized_block[idx] || exit_states[idx] != state;
        initialized_block[idx] = true;
        if changed {
            exit_states[idx] = state;
            for &succ in cfg.successors(bb_id) {
                if !in_queue[succ.index()] {
                    in_queue[succ.index()] = true;
                    worklist.push_back(succ);
                }
            }
        }
    }

    entry_states
}

fn rvalue_loans(
    rvalue: &Rvalue,
    loc: Location,
    loans: &LoanTable,
    state: &[BTreeSet<usize>],
) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    match rvalue {
        Rvalue::Ref { place, .. } => {
            if let Some(&id) = loans.by_location.get(&loc) {
                out.insert(id);
            }
            if matches!(place.projection.first(), Some(ProjectionElem::Deref))
                && let Some(base_loans) = state.get(place.local.index())
            {
                out.extend(base_loans.iter().copied());
            }
        }
        Rvalue::Use(op) | Rvalue::Cast(_, op, _) => {
            if let Some(&id) = loans.by_location.get(&loc) {
                out.insert(id);
            }
            if let Operand::Copy(p) | Operand::Move(p) = op
                && !p.projection.contains(&ProjectionElem::Deref)
                && let Some(src_loans) = state.get(p.local.index())
            {
                out.extend(src_loans.iter().copied());
            }
        }
        Rvalue::Aggregate(_, ops) => {
            for op in ops {
                if let Operand::Copy(p) | Operand::Move(p) = op
                    && !p.projection.contains(&ProjectionElem::Deref)
                    && let Some(src_loans) = state.get(p.local.index())
                {
                    out.extend(src_loans.iter().copied());
                }
            }
        }
        Rvalue::AddressOf(_)
        | Rvalue::BinaryOp(..)
        | Rvalue::UnaryOp(..)
        | Rvalue::Len(_)
        | Rvalue::Discriminant(_) => {}
    }
    out
}

pub(super) fn transfer_reaching_stmt(
    kind: &StatementKind,
    loc: Location,
    loans: &LoanTable,
    state: &mut [BTreeSet<usize>],
) {
    match kind {
        StatementKind::Assign(dest, rvalue) => {
            let rhs = rvalue_loans(rvalue, loc, loans, state);
            if let Some(slot) = state.get_mut(dest.local.index()) {
                if dest.projection.is_empty() {
                    *slot = rhs;
                } else {
                    slot.extend(rhs);
                }
            }
        }
        StatementKind::StorageLive(local) | StatementKind::StorageDead(local) => {
            if let Some(slot) = state.get_mut(local.index()) {
                slot.clear();
            }
        }
        StatementKind::SetDiscriminant { .. } | StatementKind::Drop(_) | StatementKind::Nop => {}
    }
}

pub(super) fn transfer_reaching_term(
    body: &Body,
    kind: &TerminatorKind,
    loc: Location,
    loans: &LoanTable,
    state: &mut [BTreeSet<usize>],
) {
    let TerminatorKind::Call {
        func,
        args,
        destination,
        target,
    } = kind
    else {
        return;
    };
    if target.is_none() {
        return;
    }
    let mut rhs = BTreeSet::new();
    if let Some(&id) = loans.by_location.get(&loc) {
        rhs.insert(id);
    }
    for arg in args {
        if let Some(place) = operand_place(arg)
            && !place.projection.contains(&ProjectionElem::Deref)
            && let Some(src) = state.get(place.local.index())
        {
            rhs.extend(src.iter().copied());
        }
    }
    let name = call_intrinsic_name(body, func);
    if name.is_some_and(wait_intrinsic) {
        for arg in args {
            if let Some(place) = operand_place(arg)
                && let Some(slot) = state.get_mut(place.local.index())
            {
                slot.clear();
            }
        }
        rhs.clear();
    }
    if dest_holds_loans(body, destination)
        && let Some(slot) = state.get_mut(destination.local.index())
    {
        if destination.projection.is_empty() {
            *slot = rhs;
        } else {
            slot.extend(rhs);
        }
    }
}

fn dest_holds_loans(body: &Body, destination: &Place) -> bool {
    body.local_decl(destination.local).is_some_and(|decl| {
        matches!(
            decl.ty,
            TyKind::StrView
                | TyKind::VectorRef(_)
                | TyKind::MapRef(_)
                | TyKind::StructRef(_)
                | TyKind::StructMut(_)
                | TyKind::Slice(_)
                | TyKind::SliceMut(_)
                | TyKind::Tokens
                | TyKind::Ptr(_)
                | TyKind::PtrMut(_)
                | TyKind::Thread(_)
                | TyKind::Guard
        )
    })
}

fn wait_intrinsic(name: &str) -> bool {
    matches!(name, "thread_wait" | "pool_join")
}

fn call_intrinsic_name<'a>(body: &'a Body, func: &Operand) -> Option<&'a str> {
    match func {
        Operand::Constant(constant) => match constant.value {
            ConstValue::FnDef(def) => body.meta.intrinsics.get(&def).map(String::as_str),
            _ => None,
        },
        _ => None,
    }
}

fn view_intrinsic(name: &str) -> bool {
    matches!(name, "slice_view" | "string_view" | "tokens")
}

fn slice_intrinsic(name: &str) -> bool {
    matches!(name, "slice_of" | "slice_range")
}

fn index_view_intrinsic(name: &str, body: &Body, destination: &Place) -> bool {
    matches!(name, "vec_index" | "str_vec_index" | "slice_index" | "vec_index_of")
        && dest_holds_loans(body, destination)
}

fn operand_place(op: &Operand) -> Option<&Place> {
    match op {
        Operand::Copy(place) | Operand::Move(place) => Some(place),
        Operand::Constant(_) => None,
    }
}
