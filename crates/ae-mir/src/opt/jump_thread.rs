//! Constant assertion folding and conditional jump threading passes.

use crate::analysis::LivenessAnalysis;
use crate::ir::{
    BasicBlockId, Body, ConstValue, Operand, Rvalue, StatementKind, TerminatorKind,
};

use super::cfg_simplify::prune_unreachable_blocks;
use super::const_fold::const_switch_key;
use super::copy_prop::LocalFacts;

/// Folds `TerminatorKind::Assert` whose condition is a boolean constant
/// matching `expected` directly into `TerminatorKind::Goto`.
///
/// Assertions where `val != expected` are never folded so guaranteed traps are
/// preserved.
pub fn fold_constant_asserts(body: &mut Body) -> usize {
    let mut folded = 0usize;

    for bb in &mut body.basic_blocks {
        let Some(term) = &mut bb.terminator else {
            continue;
        };
        if let TerminatorKind::Assert {
            cond: Operand::Constant(c),
            expected,
            target,
            ..
        } = &term.kind
            && c.value == ConstValue::Bool(*expected)
        {
            term.kind = TerminatorKind::Goto { target: *target };
            folded += 1;
        }
    }

    folded
}

/// Threads `Goto { target: T }` edges when `T` is an empty forwarding block
/// ending in `SwitchInt` on a non-borrowed bare local whose constant value is
/// assigned by the predecessor block's final statement, pruning any blocks that
/// become unreachable so the resulting CFG remains valid.
pub fn thread_conditional_jumps(body: &mut Body) -> usize {
    let threaded = thread_conditional_jumps_pass(body);
    if threaded > 0 {
        prune_unreachable_blocks(body);
    }
    threaded
}

pub(super) fn thread_conditional_jumps_pass(body: &mut Body) -> usize {
    if body.basic_blocks.is_empty() {
        return 0;
    }

    let facts = LocalFacts::collect(body);
    let liveness = LivenessAnalysis::analyze(body);
    let mut updates = Vec::new();

    for b_idx in 0..body.basic_blocks.len() {
        if let Some(resolved) = resolve_conditional_jump(body, b_idx, &facts, &liveness) {
            updates.push((b_idx, resolved));
        }
    }

    let threaded = updates.len();
    for (b_idx, resolved) in updates {
        if let Some(term) = &mut body.basic_blocks[b_idx].terminator {
            term.kind = TerminatorKind::Goto { target: resolved };
        }
    }

    threaded
}

fn resolve_conditional_jump(
    body: &Body,
    b_idx: usize,
    facts: &LocalFacts,
    liveness: &LivenessAnalysis,
) -> Option<BasicBlockId> {
    let b_bb = &body.basic_blocks[b_idx];
    let TerminatorKind::Goto { target } = b_bb.terminator.as_ref()?.kind else {
        return None;
    };

    let t_idx = target.index();
    if t_idx == b_idx || t_idx >= body.basic_blocks.len() {
        return None;
    }

    let t_bb = &body.basic_blocks[t_idx];
    if !t_bb.statements.is_empty() {
        return None;
    }

    let TerminatorKind::SwitchInt { discr, targets } = &t_bb.terminator.as_ref()?.kind else {
        return None;
    };

    let (local, is_move) = match discr {
        Operand::Copy(place) if place.projection.is_empty() => (place.local, false),
        Operand::Move(place) if place.projection.is_empty() => (place.local, true),
        _ => return None,
    };

    if facts.borrowed.get(local.index()) != Some(&false) {
        return None;
    }

    let StatementKind::Assign(lhs, Rvalue::Use(Operand::Constant(constant))) =
        &b_bb.statements.last()?.kind
    else {
        return None;
    };
    if !lhs.projection.is_empty() || lhs.local != local {
        return None;
    }

    let key = const_switch_key(constant)?;
    let resolved = targets
        .cases
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, tgt)| *tgt)
        .unwrap_or(targets.otherwise);

    if is_move && liveness.live_in(resolved).contains(&local) {
        return None;
    }

    (resolved != target).then_some(resolved)
}
