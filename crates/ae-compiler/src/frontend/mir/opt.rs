//! Legacy MIR optimization passes: constant propagation, folding, CFG simplification, and drop elaboration.

use std::collections::{HashMap, HashSet};

use super::{MirBlock, MirFunction, MirOperand, MirPlace, MirRvalue};
use crate::frontend::cfg::CfgTerminator;
use crate::frontend::{Expr, Kind, Type, drops};

// M2.10 MIR Constant Propagation and Folding + Dead Temporary Elimination.
// Performs block-local constant propagation and checked integer/boolean
// constant folding, preserves checked overflow/division-by-zero semantics
// by leaving trapping operations unfolded, folds constant Branch conditions
// into unconditional Goto terminators, and eliminates unreferenced pure
// temporaries.
pub(in crate::frontend) fn optimize_function(function: &mut MirFunction) {
    for block in &mut function.blocks {
        optimize_block(block);
    }
    simplify_cfg(function);
}

// M2.4: drop elaboration over the optimized graph. Removing a release list can
// leave a block with no statements at all, which is exactly the trampoline
// shape the edge simplifier threads through, so it runs once more afterwards.
// Neither pass can invalidate the other: threading and fusion only retarget
// edges and preserve statement order, and a pruned block is unreachable.
pub(in crate::frontend) fn elaborate_drops(function: &mut MirFunction) -> drops::DropStats {
    let stats = drops::elaborate(function);
    // Same diagnostic channel as the phase split (M2.4 evidence): counts of
    // releases kept, kept without proof, and proven redundant, per function.
    if std::env::var_os("AE_DROP_STATS").is_some() {
        eprintln!(
            "ae drops: fn #{} kept={} kept_mixed={} elided_moved={} elided_uninit={}",
            function.id, stats.kept, stats.kept_mixed, stats.elided_dropped, stats.elided_uninit
        );
    }
    simplify_cfg(function);
    stats
}

// M2.10 MIR Unreachable Block Elimination and CFG simplification.
//
// Control-flow lowering creates blocks no path reaches: the continuation a
// fully-returning arm abandoned, the join every arm returned past, the
// pending tail of a function that always returns. Constant branch folding
// (above) orphans more of them. This pass threads edges through empty
// trampoline blocks, collapses a branch whose resolved targets coincide
// (only when the condition is side-effect free), drops every block that is
// unreachable from the entry, and fuses a block into the one block that
// unconditionally jumps to it.
//
// Block ids stay stable — nothing is renumbered — so printed MIR keeps its
// block names and every surviving edge keeps pointing at the same block.
// `validate` therefore checks id membership rather than a dense range.
// Dropping a block no terminator points at, and retargeting an edge through a
// block that carries no bindings and only a `Goto`, cannot change behavior.
fn simplify_cfg(function: &mut MirFunction) {
    // Each round either retargets an edge or removes a block; both are finite,
    // but pruning can expose a new trampoline, so iterate to a fixed point.
    let rounds = function.blocks.len() + 1;
    for _ in 0..rounds {
        let threaded = thread_edges(&mut function.blocks);
        let pruned = retain_reachable(&mut function.blocks);
        let merged = merge_linear_blocks(&mut function.blocks);
        if !threaded && !pruned && !merged {
            return;
        }
    }
}

// Resolve an edge target through a chain of empty `Goto` blocks. A cycle of
// empty blocks resolves to the first block already visited, so threading
// never loops forever and never rewrites an infinite loop into a different
// one.
fn resolve_target(target: usize, trampolines: &HashMap<usize, usize>) -> usize {
    let mut current = target;
    let mut seen = HashSet::new();
    while let Some(next) = trampolines.get(&current) {
        if !seen.insert(current) {
            return current;
        }
        current = *next;
    }
    current
}

fn thread_edges(blocks: &mut [MirBlock]) -> bool {
    // Only bypass a trampoline when both views agree that it is empty.
    let trampolines: HashMap<usize, usize> = blocks
        .iter()
        .filter(|block| block.bindings.is_empty() && block.statements.is_empty())
        .filter_map(|block| match block.terminator {
            CfgTerminator::Goto(next) => Some((block.id, next)),
            _ => None,
        })
        .collect();
    let mut changed = false;
    for block in blocks.iter_mut() {
        let replacement = match &block.terminator {
            CfgTerminator::Goto(target) => {
                let resolved = resolve_target(*target, &trampolines);
                (resolved != *target).then_some(CfgTerminator::Goto(resolved))
            }
            CfgTerminator::Branch(cond, then_target, else_target) => {
                let then_target_now = resolve_target(*then_target, &trampolines);
                let else_target_now = resolve_target(*else_target, &trampolines);
                if then_target_now == else_target_now && condition_is_pure(cond) {
                    Some(CfgTerminator::Goto(then_target_now))
                } else if then_target_now != *then_target || else_target_now != *else_target {
                    Some(CfgTerminator::Branch(cond.clone(), then_target_now, else_target_now))
                } else {
                    None
                }
            }
            CfgTerminator::Switch(subject, path, layout, targets, default) => {
                let resolved: Vec<(usize, usize)> = targets
                    .iter()
                    .map(|(v, t)| (*v, resolve_target(*t, &trampolines)))
                    .collect();
                let resolved_default = default.map(|d| resolve_target(d, &trampolines));
                (resolved != *targets || resolved_default != *default)
                    .then_some(CfgTerminator::Switch(*subject, path.clone(), *layout, resolved, resolved_default))
            }
            _ => None,
        };
        if let Some(terminator) = replacement {
            block.terminator = terminator;
            changed = true;
        }
    }
    changed
}

// A condition may be dropped only when evaluating it cannot be observed.
// Conditions keep their whole source form in the CFG, so a call in one is a
// real side effect (§2.2 Rule 7: optimizations must not change behavior).
fn condition_is_pure(expr: &Expr) -> bool {
    match expr {
        Expr::Number(..) | Expr::FloatLit(..) | Expr::BoolLit(..) | Expr::CharLit(..) | Expr::Unit => true,
        Expr::Variable(_, Type::Int(_) | Type::Bool | Type::Float(_) | Type::Char | Type::Unit, ..) => true,
        Expr::Not(value) => condition_is_pure(value),
        Expr::Binary(left, op, right, ..) => {
            // Arithmetic can trap on overflow or division by zero.
            matches!(op, Kind::And | Kind::Or | Kind::EqEq | Kind::NotEq
                | Kind::Less | Kind::LessEq | Kind::Greater | Kind::GreaterEq)
                && condition_is_pure(left) && condition_is_pure(right)
        }
        _ => false,
    }
}

fn retain_reachable(blocks: &mut Vec<MirBlock>) -> bool {
    let Some(entry) = blocks.first().map(|block| block.id) else { return false };
    let successors: HashMap<usize, Vec<usize>> = blocks
        .iter()
        .map(|block| (block.id, terminator_targets(&block.terminator)))
        .collect();
    let mut reachable: HashSet<usize> = HashSet::new();
    let mut pending = vec![entry];
    while let Some(id) = pending.pop() {
        if !reachable.insert(id) {
            continue;
        }
        if let Some(next) = successors.get(&id) {
            pending.extend(next.iter().copied());
        }
    }
    let before = blocks.len();
    blocks.retain(|block| reachable.contains(&block.id));
    blocks.len() != before
}

// Fuse a block into the block that unconditionally jumps to it.
//
// `A --goto--> B` where B's only incoming edge is A's: every execution of B's
// bindings is immediately preceded by all of A's, so concatenating the binding
// lists into A and taking B's terminator preserves order, temporaries (ids are
// unique per function), and control flow, while removing one block and one
// edge. The entry block is never fused away because control also arrives there
// implicitly, and a self-loop is left alone.
//
// Only unconditional edges qualify. A branch's arm executes conditionally, so
// folding its bindings into the branch block would run them on the other path
// as well.
fn merge_linear_blocks(blocks: &mut Vec<MirBlock>) -> bool {
    let Some(entry) = blocks.first().map(|block| block.id) else { return false };
    let mut merged_any = false;
    loop {
        // Edge counts: a block is a fusion target only when exactly one edge
        // reaches it, and that edge is the unconditional jump we fuse over.
        let mut incoming: HashMap<usize, usize> = HashMap::new();
        for block in blocks.iter() {
            for target in terminator_targets(&block.terminator) {
                *incoming.entry(target).or_insert(0) += 1;
            }
        }
        let mut candidate = None;
        for block in blocks.iter() {
            let target = match block.terminator {
                CfgTerminator::Goto(target) => target,
                _ => continue,
            };
            if target == block.id || target == entry { continue; }
            if incoming.get(&target).copied().unwrap_or(0) != 1 { continue; }
            candidate = Some((block.id, target));
            break;
        }
        let Some((head_id, tail_id)) = candidate else { return merged_any };
        let Some(tail_index) = blocks.iter().position(|block| block.id == tail_id) else { return merged_any };
        let tail = blocks.remove(tail_index);
        let head_index = blocks.iter().position(|block| block.id == head_id).expect("fusing block present");
        let head = &mut blocks[head_index];
        let statement_offset = head.statements.len();
        head.statements.extend(tail.statements);
        // The tail's bindings keep pointing at their own statements after the
        // statement list is concatenated.
        let mut tail_bindings = tail.bindings;
        for binding in &mut tail_bindings {
            binding.owner += statement_offset;
        }
        head.bindings.extend(tail_bindings);
        head.terminator = tail.terminator;
        merged_any = true;
    }
}

fn terminator_targets(terminator: &CfgTerminator) -> Vec<usize> {
    match terminator {
        CfgTerminator::Goto(target) => vec![*target],
        CfgTerminator::Branch(_, a, b) => vec![*a, *b],
        CfgTerminator::Switch(_, _, _, targets, default) => {
            let mut out: Vec<usize> = targets.iter().map(|(_, t)| *t).collect();
            if let Some(d) = default {
                out.push(*d);
            }
            out
        }
        CfgTerminator::Return(_) | CfgTerminator::Exit(_) | CfgTerminator::Unreachable => Vec::new(),
    }
}

fn optimize_block(block: &mut MirBlock) {
    let mut local_consts: HashMap<usize, MirOperand> = HashMap::new();
    let mut temp_consts: HashMap<usize, MirOperand> = HashMap::new();

    for binding in &mut block.bindings {
        // Calls and intrinsics can write through pointers. Aggregate
        // operands can contain calls directly. Drop local facts at such
        // operations until MIR can prove which places they write.
        if !matches!(binding.rvalue, MirRvalue::Use(_) | MirRvalue::Binary(..) | MirRvalue::ClosureLit(_)) {
            local_consts.clear();
        }
        binding.rvalue = fold_rvalue(&binding.rvalue, &local_consts, &temp_consts);
        match &binding.target {
            MirPlace::Local(id, _) => {
                if let MirRvalue::Use(op) = &binding.rvalue {
                    if is_scalar_const(op) {
                        local_consts.insert(*id, op.clone());
                    } else {
                        local_consts.remove(id);
                    }
                } else {
                    local_consts.remove(id);
                }
            }
            MirPlace::Temp(id, _) => {
                if let MirRvalue::Use(op) = &binding.rvalue
                    && is_scalar_const(op)
                {
                    temp_consts.insert(*id, op.clone());
                }
            }
            MirPlace::Field(base, _, _) => {
                if let Some(root) = root_local(base) {
                    local_consts.remove(&root);
                }
            }
        }
    }

    // Fold constant branch terminators into unconditional Goto edges when the
    // condition is a known boolean constant or a local known to hold one.
    if let CfgTerminator::Branch(cond, then_target, else_target) = &block.terminator {
        let known_bool = match cond {
            Expr::BoolLit(b) => Some(*b),
            Expr::Variable(id, Type::Bool, ..) => match local_consts.get(id) {
                Some(MirOperand::Bool(b)) => Some(*b),
                _ => None,
            },
            _ => None,
        };
        if let Some(branch_taken) = known_bool {
            block.terminator = CfgTerminator::Goto(if branch_taken { *then_target } else { *else_target });
        }
    }

    // Dead temporary elimination: remove `Temp` bindings that are pure (`Use`
    // or `Binary` that already folded to `Use`) and never referenced by any
    // subsequent binding in the block. (The last binding of a statement may
    // represent a statement-level effect like `Return` or `Print`, so only
    // intermediate temporaries produced during expression decomposition that
    // become unused after folding are removed.)
    let mut used_temps: HashSet<usize> = HashSet::new();
    for binding in &block.bindings {
        collect_rvalue_temps(&binding.rvalue, &mut used_temps);
        if let MirPlace::Field(base, _, _) = &binding.target {
            collect_place_temps(base, &mut used_temps);
        }
    }
    // Keep the final binding if it targets a Temp (statement effect sink), and
    // any Temp that holds a side-effecting rvalue (Call, FnCall, Intrinsic).
    let last_idx = block.bindings.len().saturating_sub(1);
    let mut retained = Vec::with_capacity(block.bindings.len());
    for (idx, binding) in block.bindings.drain(..).enumerate() {
        if let MirPlace::Temp(tid, _) = &binding.target {
            let is_pure = matches!(binding.rvalue, MirRvalue::Use(_));
            if idx < last_idx && is_pure && !used_temps.contains(tid) {
                continue;
            }
        }
        retained.push(binding);
    }
    block.bindings = retained;
}

fn is_scalar_const(op: &MirOperand) -> bool {
    matches!(op, MirOperand::Int(_) | MirOperand::Bool(_))
}

fn root_local(place: &MirPlace) -> Option<usize> {
    match place {
        MirPlace::Local(id, _) => Some(*id),
        MirPlace::Field(base, _, _) => root_local(base),
        MirPlace::Temp(_, _) => None,
    }
}

fn subst_operand(op: &MirOperand, locals: &HashMap<usize, MirOperand>, temps: &HashMap<usize, MirOperand>) -> MirOperand {
    match op {
        MirOperand::Place(MirPlace::Local(id, _)) => locals.get(id).cloned().unwrap_or_else(|| op.clone()),
        MirOperand::Place(MirPlace::Temp(id, _)) => temps.get(id).cloned().unwrap_or_else(|| op.clone()),
        _ => op.clone(),
    }
}

fn fold_rvalue(rvalue: &MirRvalue, locals: &HashMap<usize, MirOperand>, temps: &HashMap<usize, MirOperand>) -> MirRvalue {
    match rvalue {
        MirRvalue::Use(op) => MirRvalue::Use(subst_operand(op, locals, temps)),
        MirRvalue::ShortCircuit(lhs, op, rhs) => {
            MirRvalue::ShortCircuit(subst_operand(lhs, locals, temps), op.clone(), rhs.clone())
        }
        MirRvalue::Binary(lhs, op, rhs, ty, line, column) => {
            let l = subst_operand(lhs, locals, temps);
            let r = subst_operand(rhs, locals, temps);
            if let Some(folded) = eval_binary(&l, op, &r) {
                MirRvalue::Use(folded)
            } else {
                MirRvalue::Binary(l, op.clone(), r, *ty, *line, *column)
            }
        }
        MirRvalue::Call(id, args, ret) => MirRvalue::Call(*id, args.iter().map(|a| subst_operand(a, locals, temps)).collect(), *ret),
        MirRvalue::FnCall(id, args, ret) => MirRvalue::FnCall(*id, args.iter().map(|a| subst_operand(a, locals, temps)).collect(), *ret),
        MirRvalue::FnExprCall(callee, args, ret) => MirRvalue::FnExprCall(subst_operand(callee, locals, temps), args.iter().map(|a| subst_operand(a, locals, temps)).collect(), *ret),
        MirRvalue::ClosureLit(id) => MirRvalue::ClosureLit(*id),
        MirRvalue::Intrinsic(name, args, ret) => MirRvalue::Intrinsic(name, args.iter().map(|a| subst_operand(a, locals, temps)).collect(), *ret),
        MirRvalue::Aggregate(sid, vals) => MirRvalue::Aggregate(*sid, vals.iter().map(|v| fold_rvalue(v, locals, temps)).collect()),
        MirRvalue::AdtAggregate(name, eid, vidx, vals) => MirRvalue::AdtAggregate(name, *eid, *vidx, vals.iter().map(|v| fold_rvalue(v, locals, temps)).collect()),
        MirRvalue::VecNew(vals, ty, elem, line, col) => MirRvalue::VecNew(vals.iter().map(|v| fold_rvalue(v, locals, temps)).collect(), *ty, *elem, *line, *col),
    }
}

// Checked constant evaluation (§2.2 Rule 7: optimizations must not change
// observable behavior; overflow and division/modulo by zero stay unfolded).
fn eval_binary(lhs: &MirOperand, op: &Kind, rhs: &MirOperand) -> Option<MirOperand> {
    match (lhs, rhs) {
        (MirOperand::Int(a), MirOperand::Int(b)) => match op {
            Kind::Plus => a.checked_add(*b).map(MirOperand::Int),
            Kind::Minus => a.checked_sub(*b).map(MirOperand::Int),
            Kind::Star => a.checked_mul(*b).map(MirOperand::Int),
            Kind::Slash => if *b != 0 { a.checked_div(*b).map(MirOperand::Int) } else { None },
            Kind::Percent => if *b != 0 { a.checked_rem(*b).map(MirOperand::Int) } else { None },
            Kind::Pipe => Some(MirOperand::Int(a | b)),
            Kind::Caret => Some(MirOperand::Int(a ^ b)),
            Kind::Amp => Some(MirOperand::Int(a & b)),
            Kind::Shl => (0..64).contains(b).then(|| MirOperand::Int(a.wrapping_shl(*b as u32))),
            Kind::Shr => (0..64).contains(b).then(|| MirOperand::Int(a.wrapping_shr(*b as u32))),
            Kind::EqEq => Some(MirOperand::Bool(a == b)),
            Kind::NotEq => Some(MirOperand::Bool(a != b)),
            Kind::Less => Some(MirOperand::Bool(a < b)),
            Kind::LessEq => Some(MirOperand::Bool(a <= b)),
            Kind::Greater => Some(MirOperand::Bool(a > b)),
            Kind::GreaterEq => Some(MirOperand::Bool(a >= b)),
            _ => None,
        },
        (MirOperand::Bool(a), MirOperand::Bool(b)) => match op {
            Kind::And => Some(MirOperand::Bool(*a && *b)),
            Kind::Or => Some(MirOperand::Bool(*a || *b)),
            Kind::EqEq => Some(MirOperand::Bool(a == b)),
            Kind::NotEq => Some(MirOperand::Bool(a != b)),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn collect_rvalue_temps(rvalue: &MirRvalue, used: &mut HashSet<usize>) {
    match rvalue {
        MirRvalue::Use(op) => collect_operand_temps(op, used),
        MirRvalue::ShortCircuit(lhs, ..) => collect_operand_temps(lhs, used),
        MirRvalue::Binary(a, _, b, ..) => { collect_operand_temps(a, used); collect_operand_temps(b, used); }
        MirRvalue::Call(_, args, _) | MirRvalue::FnCall(_, args, _) | MirRvalue::Intrinsic(_, args, _) => {
            for a in args { collect_operand_temps(a, used); }
        }
        MirRvalue::FnExprCall(callee, args, _) => {
            collect_operand_temps(callee, used);
            for a in args { collect_operand_temps(a, used); }
        }
        MirRvalue::Aggregate(_, vals) | MirRvalue::AdtAggregate(_, _, _, vals) | MirRvalue::VecNew(vals, ..) => {
            for v in vals { collect_rvalue_temps(v, used); }
        }
        MirRvalue::ClosureLit(_) => {}
    }
}

fn collect_operand_temps(op: &MirOperand, used: &mut HashSet<usize>) {
    if let MirOperand::Place(place) = op {
        collect_place_temps(place, used);
    }
}

pub(super) fn collect_place_temps(place: &MirPlace, used: &mut HashSet<usize>) {
    match place {
        MirPlace::Temp(id, _) => { used.insert(*id); }
        MirPlace::Field(base, _, _) => collect_place_temps(base, used),
        MirPlace::Local(_, _) => {}
    }
}
