//! Liveness-driven dead store elimination (DSE).
//!
//! Eliminates pure, non-trapping `StatementKind::Assign(place, rvalue)`
//! statements writing to a bare, non-borrowed, non-owned `Copy` scalar local
//! that is not live immediately after the statement.

use std::collections::BTreeSet;

use crate::analysis::{Cfg, InitAnalysis, InitState, LivenessAnalysis, transfer_init_stmt};
use crate::ir::{
    AssertMessage, BasicBlockId, BinOp, Body, LocalId, Operand, Place, ProjectionElem, Rvalue,
    StatementKind, TerminatorKind, UnOp,
};

use super::copy_prop::{LocalFacts, is_copy_scalar};

/// Eliminates dead pure stores to non-borrowed `Copy` scalar locals.
pub fn eliminate_dead_stores(body: &mut Body) -> usize {
    if body.basic_blocks.is_empty() {
        return 0;
    }

    let cfg = Cfg::compute(body);
    let facts = LocalFacts::collect(body);
    let init = InitAnalysis::analyze(body);
    let liveness = LivenessAnalysis::analyze(body);
    let mut removed = 0usize;

    for bb_idx in 0..body.basic_blocks.len() {
        let bb_id = BasicBlockId(bb_idx as u32);
        if !cfg.is_reachable(bb_id) {
            continue;
        }

        let stmt_len = body.basic_blocks[bb_idx].statements.len();
        if stmt_len == 0 {
            continue;
        }

        // Forward pass: determine which statements are pure and non-trapping
        // given the initialization state immediately before each statement.
        let mut state = init.entry(bb_id).to_vec();
        let mut pure_candidate = vec![false; stmt_len];
        for (i, stmt) in body.basic_blocks[bb_idx].statements.iter().enumerate() {
            if let StatementKind::Assign(place, rvalue) = &stmt.kind
                && place.projection.is_empty()
                && is_dse_candidate_local(body, &facts, place.local)
                && is_pure_rvalue(rvalue, &state)
            {
                pure_candidate[i] = true;
            }
            transfer_init_stmt(&stmt.kind, &mut state);
        }

        // Backward pass: eliminate pure stores whose target local is dead
        // immediately after the statement.
        let mut live = liveness.live_out(bb_id).clone();
        if let Some(term) = &body.basic_blocks[bb_idx].terminator {
            transfer_live_term(&term.kind, body.locals.len(), &mut live);
        }

        let mut bb_removed = 0usize;
        for i in (0..stmt_len).rev() {
            let stmt = &mut body.basic_blocks[bb_idx].statements[i];
            if pure_candidate[i]
                && let StatementKind::Assign(place, _) = &stmt.kind
                && !live.contains(&place.local)
            {
                stmt.kind = StatementKind::Nop;
                bb_removed += 1;
                continue;
            }
            transfer_live_stmt(&stmt.kind, &mut live);
        }

        if bb_removed > 0 {
            body.basic_blocks[bb_idx]
                .statements
                .retain(|stmt| !matches!(stmt.kind, StatementKind::Nop));
            removed += bb_removed;
        }
    }

    removed
}

fn is_dse_candidate_local(body: &Body, facts: &LocalFacts, local: LocalId) -> bool {
    let Some(decl) = body.local_decl(local) else {
        return false;
    };
    is_copy_scalar(decl.ty) && facts.borrowed.get(local.index()) == Some(&false)
}

fn is_pure_operand(op: &Operand, state: &[InitState]) -> bool {
    match op {
        Operand::Constant(_) => true,
        Operand::Copy(place) => {
            place.projection.is_empty() && state.get(place.local.index()) == Some(&InitState::Init)
        }
        Operand::Move(_) => false,
    }
}

fn is_pure_rvalue(rvalue: &Rvalue, state: &[InitState]) -> bool {
    match rvalue {
        Rvalue::Use(op) | Rvalue::UnaryOp(UnOp::Not, op) => is_pure_operand(op, state),
        Rvalue::BinaryOp(op, lhs, rhs) => {
            (op.is_comparison() || matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor))
                && is_pure_operand(lhs, state)
                && is_pure_operand(rhs, state)
        }
        _ => false,
    }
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
