use crate::frontend::*;
use crate::frontend::cfg::{build_cfg, CfgFunction, CfgTerminator};
use super::expr::walk_moving_expr;
use super::{walk_statement, MoveTracker};

pub(in crate::frontend) fn verify_program_moves(program: &Program) -> Result<(), String> {
    for file in &program.files {
        for function in file {
            let graph = build_cfg(function, &program.ctx);
            let walk = MoveWalk::run(&graph, &program.ctx, &program.structs, &program.enums);
            if let Some((block, var_id)) = walk {
                return Err(format!(
                    "internal: fn #{} block {} uses a variable after it was moved on every path (v{}); the parser's move rules and the CFG disagree",
                    function.id, block, var_id
                ));
            }
        }
    }
    Ok(())
}

// None when every use respects the moves the graph computes; Some((block,
// var)) on the first use-after-move, for the internal-error message.
struct MoveWalk;

impl MoveWalk {
    fn run(function: &CfgFunction, ctx: &CompileContext, structs: &[StructDef], enums: &[EnumDef]) -> Option<(usize, usize)> {
        let mut state: Vec<std::collections::HashSet<usize>> = vec![std::collections::HashSet::new(); function.blocks.len()];
        let entry = 0;
        // Worklist over blocks in id order; ids are assigned so a block's
        // successors always have higher ids except loop back-edges, which the
        // fixed-point iteration absorbs.
        let mut queue: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
        let mut in_queue = vec![false; function.blocks.len()];
        queue.push_back(entry);
        in_queue[entry] = true;
        while let Some(block_id) = queue.pop_front() {
            in_queue[block_id] = false;
            let incoming: Vec<&std::collections::HashSet<usize>> = predecessors(function, block_id)
                .into_iter()
                .map(|pred| &state[pred])
                .collect();
            let start_state = if incoming.is_empty() {
                std::collections::HashSet::new()
            } else {
                // Definitely moved on every entry path: the intersection.
                let mut meet = incoming[0].clone();
                for other in &incoming {
                    meet.retain(|id| other.contains(id));
                }
                meet
            };
            let (end_state, violation) = MoveWalk::walk_block(function, block_id, start_state.clone(), ctx, structs, enums);
            if let Some(violation) = violation {
                return Some(violation);
            }
            // Monotonic growth: the moved set only ever gains entries within
            // a block, so re-processing is bounded by the variable count.
            if end_state != state[block_id] {
                state[block_id] = end_state;
                for succ in successors(function, block_id) {
                    if !in_queue[succ] {
                        queue.push_back(succ);
                        in_queue[succ] = true;
                    }
                }
            }
        }
        None
    }

    // Walk one block's statements with the entry state; returns the exit
    // state and the first use-after-move, if any.
    fn walk_block(function: &CfgFunction, block_id: usize, mut moved: std::collections::HashSet<usize>, ctx: &CompileContext, structs: &[StructDef], enums: &[EnumDef]) -> (std::collections::HashSet<usize>, Option<(usize, usize)>) {
        let block = &function.blocks[block_id];
        for statement in &block.statements {
            if let Some(violation) = walk_statement(statement, &mut Checked(&mut moved, ctx, structs, enums)) {
                return (moved, Some((block_id, violation)));
            }
        }
        match &block.terminator {
            CfgTerminator::Return(expr) => {
                if let Some(violation) = walk_moving_expr(expr, &mut Checked(&mut moved, ctx, structs, enums)) {
                    return (moved, Some((block_id, violation)));
                }
            }
            CfgTerminator::Exit(code) => {
                if let Some(violation) = walk_moving_expr(code, &mut Checked(&mut moved, ctx, structs, enums)) {
                    return (moved, Some((block_id, violation)));
                }
            }
            _ => {}
        }
        (moved, None)
    }
}

fn predecessors(function: &CfgFunction, block_id: usize) -> Vec<usize> {
    let mut preds = Vec::new();
    for block in &function.blocks {
        let hits = match &block.terminator {
            CfgTerminator::Goto(target) => *target == block_id,
            CfgTerminator::Branch(_, a, b) => *a == block_id || *b == block_id,
            CfgTerminator::Switch(_, _, _, targets, default) => {
                targets.iter().any(|(_, t)| *t == block_id) || *default == Some(block_id)
            }
            CfgTerminator::Return(_) | CfgTerminator::Exit(_) | CfgTerminator::Unreachable => false,
        };
        if hits { preds.push(block.id); }
    }
    preds
}

fn successors(function: &CfgFunction, block_id: usize) -> Vec<usize> {
    match &function.blocks[block_id].terminator {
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

// A tracker receives the walk's events. Two instances exist: the checking
// one (the move verifier, which is the parser's counterpart) and the
// recording one (M2.4 drop elaboration, which asks "which slots does this
// statement consume or re-initialize?" without checking anything). Sharing
// the walk keeps the two answers from drifting: there is one reading of
// what counts as a move, not two.

struct Checked<'a>(&'a mut std::collections::HashSet<usize>, &'a CompileContext, &'a [StructDef], &'a [EnumDef]);

impl MoveTracker for Checked<'_> {
    fn read(&mut self, id: usize) -> Option<usize> {
        if self.0.contains(&id) { Some(id) } else { None }
    }
    fn consume(&mut self, id: usize) -> Option<usize> {
        if self.0.contains(&id) { return Some(id); }
        self.0.insert(id);
        None
    }
    fn mark(&mut self, id: usize) { self.0.insert(id); }
    fn revive(&mut self, id: usize) { self.0.remove(&id); }
    fn fn_sig(&self, sig: usize) -> Option<(Vec<Type>, Type)> { self.1.fn_sig_checked(sig) }
    fn is_owned(&self, ty: Type) -> bool { is_owned_type(ty, self.2, self.3) }
}

// The moves and re-initializations one statement performs, in the order they
