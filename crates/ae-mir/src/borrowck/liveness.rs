//! Backward local liveness analysis for NLL active-loan computation.

use std::collections::{BTreeSet, VecDeque};

use crate::analysis::Cfg;
use crate::ir::{
    AssertMessage, BasicBlockData, BasicBlockId, Body, LocalId, Operand, Place, ProjectionElem,
    Rvalue, StatementKind, TerminatorKind,
};

pub(super) fn compute_live_locals(body: &Body, cfg: &Cfg) -> Vec<BTreeSet<LocalId>> {
    let num_blocks = body.basic_blocks.len();
    let mut live_in = vec![BTreeSet::new(); num_blocks];
    let mut live_out = vec![BTreeSet::new(); num_blocks];

    if num_blocks == 0 {
        return live_out;
    }

    let mut worklist: VecDeque<BasicBlockId> = cfg.rpo.iter().rev().copied().collect();
    let mut in_queue = vec![false; num_blocks];
    for &bb in cfg.rpo.iter().rev() {
        in_queue[bb.index()] = true;
    }

    while let Some(bb_id) = worklist.pop_front() {
        let idx = bb_id.index();
        in_queue[idx] = false;
        if !cfg.is_reachable(bb_id) {
            continue;
        }

        let mut out_set = BTreeSet::new();
        for &succ in cfg.successors(bb_id) {
            if let Some(succ_in) = live_in.get(succ.index()) {
                out_set.extend(succ_in.iter().copied());
            }
        }
        live_out[idx] = out_set.clone();

        let mut live = out_set;
        if let Some(bb) = body.basic_blocks.get(idx) {
            if let Some(term) = &bb.terminator {
                transfer_live_term(&term.kind, body.locals.len(), &mut live);
            }
            for stmt in bb.statements.iter().rev() {
                transfer_live_stmt(&stmt.kind, &mut live);
            }
        }

        if live_in[idx] != live {
            live_in[idx] = live;
            for &pred in cfg.predecessors(bb_id) {
                if !in_queue[pred.index()] {
                    in_queue[pred.index()] = true;
                    worklist.push_back(pred);
                }
            }
        }
    }

    live_out
}

/// Computes `live_before` for each statement index `0..bb.statements.len()` and the terminator
/// at `bb.statements.len()`.
pub(super) fn compute_block_stmt_liveness(
    bb: &BasicBlockData,
    local_count: usize,
    live_after_block: BTreeSet<LocalId>,
) -> Vec<BTreeSet<LocalId>> {
    let total = bb.statements.len() + 1;
    let mut result = vec![BTreeSet::new(); total];
    let mut live = live_after_block;

    if let Some(term) = &bb.terminator {
        transfer_live_term(&term.kind, local_count, &mut live);
    }
    if let Some(slot) = result.get_mut(bb.statements.len()) {
        *slot = live.clone();
    }

    for (idx, stmt) in bb.statements.iter().enumerate().rev() {
        transfer_live_stmt(&stmt.kind, &mut live);
        if let Some(slot) = result.get_mut(idx) {
            *slot = live.clone();
        }
    }

    result
}

fn collect_place_uses(place: &Place, include_base: bool, uses: &mut BTreeSet<LocalId>) {
    if include_base {
        uses.insert(place.local);
    }
    for elem in &place.projection {
        if let ProjectionElem::Index(idx_local) = elem {
            uses.insert(*idx_local);
        }
    }
}

fn collect_operand_uses(op: &Operand, uses: &mut BTreeSet<LocalId>) {
    match op {
        Operand::Copy(place) | Operand::Move(place) => collect_place_uses(place, true, uses),
        Operand::Constant(_) => {}
    }
}

fn collect_rvalue_uses(rvalue: &Rvalue, uses: &mut BTreeSet<LocalId>) {
    match rvalue {
        Rvalue::Use(op) | Rvalue::UnaryOp(_, op) | Rvalue::Cast(_, op, _) => {
            collect_operand_uses(op, uses);
        }
        Rvalue::Ref { place, .. }
        | Rvalue::AddressOf(place)
        | Rvalue::Len(place)
        | Rvalue::Discriminant(place) => {
            collect_place_uses(place, true, uses);
        }
        Rvalue::BinaryOp(_, lhs, rhs) => {
            collect_operand_uses(lhs, uses);
            collect_operand_uses(rhs, uses);
        }
        Rvalue::Aggregate(_, ops) => {
            for op in ops {
                collect_operand_uses(op, uses);
            }
        }
    }
}

fn transfer_live_stmt(kind: &StatementKind, live: &mut BTreeSet<LocalId>) {
    match kind {
        StatementKind::Assign(place, rvalue) => {
            let mut uses = BTreeSet::new();
            collect_rvalue_uses(rvalue, &mut uses);
            if place.projection.is_empty() {
                live.remove(&place.local);
            } else {
                collect_place_uses(place, true, &mut uses);
            }
            live.extend(uses);
        }
        StatementKind::StorageLive(local) | StatementKind::StorageDead(local) => {
            live.remove(local);
        }
        StatementKind::SetDiscriminant { place, .. } | StatementKind::Drop(place) => {
            collect_place_uses(place, true, live);
        }
        StatementKind::Nop => {}
    }
}

fn transfer_live_term(kind: &TerminatorKind, local_count: usize, live: &mut BTreeSet<LocalId>) {
    match kind {
        TerminatorKind::Return => {
            if local_count > 0 {
                live.insert(LocalId::RETURN_PLACE);
            }
        }
        TerminatorKind::SwitchInt { discr, .. } => collect_operand_uses(discr, live),
        TerminatorKind::Call {
            func,
            args,
            destination,
            ..
        } => {
            let mut uses = BTreeSet::new();
            collect_operand_uses(func, &mut uses);
            for arg in args {
                collect_operand_uses(arg, &mut uses);
            }
            if destination.projection.is_empty() {
                live.remove(&destination.local);
            } else {
                collect_place_uses(destination, true, &mut uses);
            }
            live.extend(uses);
        }
        TerminatorKind::Drop { place, .. } => collect_place_uses(place, true, live),
        TerminatorKind::Assert { cond, msg, .. } => {
            collect_operand_uses(cond, live);
            match msg {
                AssertMessage::BoundsCheck { len, index } => {
                    collect_operand_uses(len, live);
                    collect_operand_uses(index, live);
                }
                AssertMessage::DivisionByZero(op) | AssertMessage::RemainderByZero(op) => {
                    collect_operand_uses(op, live);
                }
                AssertMessage::Overflow(_, lhs, rhs) => {
                    collect_operand_uses(lhs, live);
                    collect_operand_uses(rhs, live);
                }
                AssertMessage::Custom(_) => {}
            }
        }
        TerminatorKind::Goto { .. } | TerminatorKind::Unreachable => {}
    }
}
