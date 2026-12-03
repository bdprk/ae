//! CFG simplification passes: unreachable-block pruning, jump-chain
//! compression, and `SwitchInt` simplification.

use std::collections::BTreeSet;

use crate::analysis::{Cfg, InitAnalysis, InitState, LivenessAnalysis, transfer_init_stmt};
use crate::ir::{BasicBlockId, Body, LocalId, Operand, TerminatorKind};

/// Removes basic blocks unreachable from `bb0` and compacts `BasicBlockId`s.
pub fn prune_unreachable_blocks(body: &mut Body) -> usize {
    if body.basic_blocks.is_empty() {
        return 0;
    }

    let cfg = Cfg::compute(body);
    let old_len = body.basic_blocks.len();
    let mut remap = vec![None; old_len];
    let mut next_id = 0u32;

    for (idx, &is_reach) in cfg.reachable.iter().enumerate() {
        if is_reach {
            remap[idx] = Some(BasicBlockId(next_id));
            next_id += 1;
        }
    }

    let pruned = old_len - next_id as usize;
    if pruned == 0 {
        return 0;
    }

    let mut new_blocks = Vec::with_capacity(next_id as usize);
    for (idx, mut bb) in body.basic_blocks.drain(..).enumerate() {
        if remap[idx].is_some() {
            if let Some(term) = &mut bb.terminator {
                remap_terminator_targets(&mut term.kind, &remap);
            }
            new_blocks.push(bb);
        }
    }
    body.basic_blocks = new_blocks;
    pruned
}

/// Threads edges through empty `Goto`-only basic blocks.
pub fn compress_goto_chains(body: &mut Body) -> usize {
    let n = body.basic_blocks.len();
    if n == 0 {
        return 0;
    }

    let mut resolved = Vec::with_capacity(n);
    for idx in 0..n {
        resolved.push(resolve_goto_target(body, BasicBlockId(idx as u32)));
    }

    let mut threaded = 0usize;
    for bb in &mut body.basic_blocks {
        if let Some(term) = &mut bb.terminator {
            threaded += thread_terminator_targets(&mut term.kind, &resolved);
        }
    }
    threaded
}

/// Prunes `SwitchInt` arms whose target equals `otherwise` and converts
/// trivial `SwitchInt` terminators (0 remaining arms) into `Goto`.
pub fn simplify_switches(body: &mut Body) -> usize {
    if body.basic_blocks.is_empty() {
        return 0;
    }

    let init = InitAnalysis::analyze(body);
    let liveness = LivenessAnalysis::analyze(body);
    let mut simplified = 0usize;

    for bb_idx in 0..body.basic_blocks.len() {
        let bb_id = BasicBlockId(bb_idx as u32);
        let mut init_state = init.entry(bb_id).to_vec();
        for stmt in &body.basic_blocks[bb_idx].statements {
            transfer_init_stmt(&stmt.kind, &mut init_state);
        }

        let Some(term) = &mut body.basic_blocks[bb_idx].terminator else {
            continue;
        };
        let TerminatorKind::SwitchInt { discr, targets } = &mut term.kind else {
            continue;
        };

        let before = targets.cases.len();
        let otherwise = targets.otherwise;
        targets.cases.retain(|&(_, target)| target != otherwise);
        let pruned_arms = targets.cases.len() < before;

        let converted_to_goto = if targets.cases.is_empty()
            && is_switch_discr_droppable(discr, &init_state, liveness.live_in(otherwise))
        {
            term.kind = TerminatorKind::Goto { target: otherwise };
            true
        } else {
            false
        };

        if pruned_arms || converted_to_goto {
            simplified += 1;
        }
    }

    simplified
}

fn is_switch_discr_droppable(
    discr: &Operand,
    init_state: &[InitState],
    otherwise_live_in: &BTreeSet<LocalId>,
) -> bool {
    match discr {
        Operand::Constant(_) => true,
        Operand::Copy(place) => {
            place.projection.is_empty()
                && init_state.get(place.local.index()) == Some(&InitState::Init)
        }
        Operand::Move(place) => {
            place.projection.is_empty()
                && init_state.get(place.local.index()) == Some(&InitState::Init)
                && !otherwise_live_in.contains(&place.local)
        }
    }
}

fn resolve_goto_target(body: &Body, start: BasicBlockId) -> BasicBlockId {
    let n = body.basic_blocks.len();
    let mut visited = vec![false; n];
    let mut cur = start;

    while cur.index() < n && !visited[cur.index()] {
        visited[cur.index()] = true;
        let bb = &body.basic_blocks[cur.index()];
        if bb.statements.is_empty()
            && let Some(term) = &bb.terminator
            && let TerminatorKind::Goto { target } = term.kind
            && target != cur
        {
            cur = target;
            continue;
        }
        break;
    }

    cur
}

fn remap_target(target: &mut BasicBlockId, remap: &[Option<BasicBlockId>]) {
    if let Some(Some(new_id)) = remap.get(target.index()) {
        *target = *new_id;
    }
}

fn remap_terminator_targets(kind: &mut TerminatorKind, remap: &[Option<BasicBlockId>]) {
    match kind {
        TerminatorKind::Goto { target } | TerminatorKind::Assert { target, .. } => {
            remap_target(target, remap);
        }
        TerminatorKind::SwitchInt { targets, .. } => {
            for (_, target) in &mut targets.cases {
                remap_target(target, remap);
            }
            remap_target(&mut targets.otherwise, remap);
        }
        TerminatorKind::Call { target, .. } => {
            if let Some(t) = target {
                remap_target(t, remap);
            }
        }
        TerminatorKind::Drop { target, unwind, .. } => {
            remap_target(target, remap);
            if let Some(u) = unwind {
                remap_target(u, remap);
            }
        }
        TerminatorKind::Return | TerminatorKind::Unreachable => {}
    }
}

fn thread_target(target: &mut BasicBlockId, resolved: &[BasicBlockId]) -> usize {
    if let Some(&new_target) = resolved.get(target.index())
        && new_target != *target
    {
        *target = new_target;
        1
    } else {
        0
    }
}

fn thread_terminator_targets(kind: &mut TerminatorKind, resolved: &[BasicBlockId]) -> usize {
    match kind {
        TerminatorKind::Goto { target } | TerminatorKind::Assert { target, .. } => {
            thread_target(target, resolved)
        }
        TerminatorKind::SwitchInt { targets, .. } => {
            let mut count = 0;
            for (_, target) in &mut targets.cases {
                count += thread_target(target, resolved);
            }
            count += thread_target(&mut targets.otherwise, resolved);
            count
        }
        TerminatorKind::Call { target, .. } => {
            if let Some(t) = target {
                thread_target(t, resolved)
            } else {
                0
            }
        }
        TerminatorKind::Drop { target, unwind, .. } => {
            let mut count = thread_target(target, resolved);
            if let Some(u) = unwind {
                count += thread_target(u, resolved);
            }
            count
        }
        TerminatorKind::Return | TerminatorKind::Unreachable => 0,
    }
}
