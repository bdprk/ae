use crate::frontend::*;
use crate::frontend::cfg::{build_cfg, CfgTerminator};
use crate::frontend::movewalk::{expr_reads, statement_reads};
use super::MutSigs;
use super::regions::{
    dominators, places_overlap, statement_releases, statement_targets, successors,
    terminator_releases_conflict, view_borrow_introduced, view_covers_write, views_by_base,
    NllRegions, ReleaseInputs,
};

pub(in crate::frontend) fn adjudicate_borrow_spawns(function: &Function, spawns: &[(usize, Vec<usize>, usize)], ctx: &CompileContext) -> Result<(), String> {
    if spawns.is_empty() { return Ok(()); }
    let graph = build_cfg(function, ctx);
    for (cid, _borrowed, _offset) in spawns {
        // The joins: blocks containing a `wait` of this spawn's handle; the
        // spawn site: the `Declare` binding a handle from THIS closure's
        // spawn expression. A borrow-capture spawn that never binds a handle
        // cannot be waited and is rejected outright.
        let mut join_blocks: Vec<usize> = Vec::new();
        let mut spawn_site: Option<(usize, usize, usize)> = None;
        for block in &graph.blocks {
            for (index, statement) in block.statements.iter().enumerate() {
                if let Statement::Declare(id, expr) = statement
                    && let Expr::Spawn(_, callable, ..) = expr {
                        let spawned_here = match &**callable {
                            Expr::ClosureLit(lit) => lit == cid,
                            Expr::Variable(_, Type::Closure(lit), ..) => lit == cid,
                            _ => false,
                        };
                        if spawned_here {
                            spawn_site = Some((block.id, index + 1, *id));
                        }
                    }
            }
        }
        let Some((spawn_block, spawn_index, handle)) = spawn_site else {
            return Err("a spawn with borrowed captures must bind its handle to a name and wait it; an unnamed handle could never be joined".to_owned());
        };
        for block in &graph.blocks {
            for statement in &block.statements {
                if wait_targets(statement).contains(&handle) {
                    join_blocks.push(block.id);
                }
            }
        }
        // Forward walk over unjoined paths.
        let mut visited: std::collections::HashSet<usize> = std::collections::HashSet::new();
        let mut stack: Vec<(usize, usize)> = vec![(spawn_block, spawn_index)];
        let mut escaped = false;
        while let Some((block_id, from_index)) = stack.pop() {
            let _ = from_index;
            if !visited.insert(block_id) { continue; }
            if join_blocks.contains(&block_id) { continue; }
            let Some(block) = graph.blocks.iter().find(|b| b.id == block_id) else { continue };
            let start = if block_id == spawn_block { spawn_index } else { 0 };
            if block.statements[start..].iter().any(|statement| wait_targets(statement).contains(&handle)) {
                // Joined on this path: nothing after the wait can escape.
                continue;
            }
            match &block.terminator {
                CfgTerminator::Return(_) | CfgTerminator::Exit(_) => { escaped = true; break; }
                CfgTerminator::Goto(target) => stack.push((*target, 0)),
                CfgTerminator::Branch(_, yes, no) => { stack.push((*yes, 0)); stack.push((*no, 0)); }
                CfgTerminator::Switch(_, _, _, targets, default) => {
                    for (_, target) in targets { stack.push((*target, 0)); }
                    if let Some(d) = default { stack.push((*d, 0)); }
                }
                // main's tail is an implicit exit; other functions' tails
                // fail loudly at runtime, which aborts the process — both
                // escape the frame.
                CfgTerminator::Unreachable => { escaped = true; break; }
            }
        }
        if escaped {
            return Err("spawn borrows from the caller but the handle is not joined before this function exits on every path; add a wait of the handle on the escaping path".to_owned());
        }
    }
    Ok(())
}

// The handle variables a statement's `wait` reads: `let v = wait(t);` and a
// wait inside a larger expression both count (ADR-0215).
fn wait_targets(statement: &Statement) -> Vec<usize> {
    let mut out = Vec::new();
    collect_waits_stmt(statement, &mut out);
    out
}

fn collect_waits_stmt(statement: &Statement, out: &mut Vec<usize>) {
    match statement {
        Statement::Return(expr, _)
        | Statement::Declare(_, expr)
        | Statement::Assign(_, expr, _)
        | Statement::AssignFromField { value: expr, .. } =>
            collect_waits_expr(expr, out),
        // ADR-0250: the declared value may itself be a wait result (the
        // forfeit shape does not apply to threads, but the walk stays total).
        Statement::DeclareFromField { value: expr, .. } | Statement::ReturnField { value: expr, .. } => collect_waits_expr(expr, out),
        Statement::DeclareFromElement { value: expr, .. } => collect_waits_expr(expr, out),
        Statement::Print(Printed::Expr(expr)) => collect_waits_expr(expr, out),
        Statement::If(cond, yes, no) => {
            collect_waits_expr(cond, out);
            for s in yes { collect_waits_stmt(s, out); }
            for s in no { collect_waits_stmt(s, out); }
        }
        Statement::While(cond, body) => {
            collect_waits_expr(cond, out);
            for s in body { collect_waits_stmt(s, out); }
        }
        Statement::Match(_, _, arms) => {
            for arm in arms { for s in &arm.body { collect_waits_stmt(s, out); } }
        }
        Statement::AtomicStore(handle, value) | Statement::SharedSet(handle, value, _) => {
            collect_waits_expr(handle, out);
            collect_waits_expr(value, out);
        }
        Statement::ChanClose(handle) => {
            collect_waits_expr(handle, out);
        }
        Statement::TaskSpawn(ex, slots, callable, ..) | Statement::ScopeSpawn(ex, slots, callable, ..) | Statement::PoolSpawn(ex, slots, callable, ..) => {
            collect_waits_expr(ex, out);
            for slot in slots { collect_waits_expr(slot, out); }
            collect_waits_expr(callable, out);
        }
        Statement::TaskYield => {}
        _ => {}
    }
}

fn collect_waits_expr(expr: &Expr, out: &mut Vec<usize>) {
    if let Expr::Wait(handle, ..) = expr
        && let Expr::Variable(id, Type::Thread(_), ..) = &**handle {
            out.push(*id);
        }
    match expr {
        Expr::Spawn(slots, callable, ..) => {
            for slot in slots { collect_waits_expr(slot, out); }
            collect_waits_expr(callable, out);
        }
        Expr::Wait(handle, ..) => collect_waits_expr(handle, out),
        Expr::Binary(a, _, b, ..) => { collect_waits_expr(a, out); collect_waits_expr(b, out); }
        Expr::Call(_, args, _) | Expr::FnCall(_, args, _, _) => {
            for arg in args {
                match arg {
                    Argument::Value(e) | Argument::View(e) => collect_waits_expr(e, out),
                    Argument::Borrow(..) | Argument::FnPtr(..) => {}
                }
            }
        }
        Expr::FnExprCall(callee, args, _, _) => {
            collect_waits_expr(callee, out);
            for arg in args {
                match arg {
                    Argument::Value(e) | Argument::View(e) => collect_waits_expr(e, out),
                    Argument::Borrow(..) | Argument::FnPtr(..) => {}
                }
            }
        }
        _ => {}
    }
}

pub(in crate::frontend) fn adjudicate_deferred(function: &Function, conflicts: &[(usize, usize, String, &'static str, Option<String>)], mut_sigs: &MutSigs, ctx: &CompileContext) -> Result<(), String> {
    if conflicts.is_empty() { return Ok(()); }
    let graph = build_cfg(function, ctx);
    let view_borrows: Vec<(usize, usize, Option<String>)> = graph.blocks.iter()
        .flat_map(|block| block.statements.iter())
        .filter_map(view_borrow_introduced)
        .collect();
    let introductions: HashMap<usize, (usize, usize)> = graph.blocks.iter()
        .flat_map(|block| {
            block.statements.iter().enumerate()
                .filter_map(|(index, statement)| view_borrow_introduced(statement).map(|(view, _, _)| (view, (block.id, index))))
        })
        .collect();
    let nll = NllRegions::compute(&graph, &view_borrows);
    let dom = dominators(&graph);
    let views_by_base = views_by_base(&view_borrows);
    let release_inputs = ReleaseInputs { mut_sigs, views_by_base: &views_by_base, ctx };
    for block in &graph.blocks {
        let mut suffix: Vec<std::collections::HashSet<usize>> = vec![std::collections::HashSet::new(); block.statements.len() + 1];
        for index in (0..block.statements.len()).rev() {
            let mut here = suffix[index + 1].clone();
            here.extend(statement_reads(&block.statements[index]));
            suffix[index] = here;
        }
        suffix[block.statements.len()].extend(match &block.terminator {
            CfgTerminator::Return(expr) | CfgTerminator::Exit(expr) => expr_reads(expr),
            CfgTerminator::Branch(cond, ..) => expr_reads(cond),
            CfgTerminator::Switch(subject, ..) => vec![*subject],
            _ => Vec::new(),
        });
        let live_out: std::collections::HashSet<usize> = successors(&graph, block.id)
            .iter()
            .flat_map(|succ| nll.live_in.get(succ).into_iter().flatten().copied())
            .collect();
        for (index, statement) in block.statements.iter().enumerate() {
            // Both kinds of sites re-home or release the bytes a view points
            // at: a write releases them in place; a move hands them to a new
            // owner that may die before the view does. Either way the view
            // must be dead by then — introduced before the statement
            // dominates it and read on no later path. The places decide the
            // overlap: a field write only touches that field's bytes (L2).
            let mut targets = statement_targets(statement);
            let ordered_conflict = statement_releases(statement, &release_inputs);
            if std::env::var_os("AE_RELEASE_DEBUG").is_some() { eprintln!("DEBUG adjudicate b{} i{} stmt-targets={:?} ordered-rel={:?} viol={:?} view_borrows={:?} mut_sigs={:?}", block.id, index, statement_targets(statement), ordered_conflict.released, ordered_conflict.violated, view_borrows, mut_sigs); }
            if ordered_conflict.violated.is_some() {
                let (_, _, name, verb, _) = &conflicts[0];
                return Err(format!("cannot {verb} '{name}' while a view binding of it may still be read"));
            }
            targets.extend(ordered_conflict.released.iter().map(|base| (*base, None)));
            if targets.is_empty() { continue; }
            let mut live_at_write = suffix[index + 1].clone();
            live_at_write.extend(&live_out);
            let covered = view_borrows.iter()
                .any(|&(view, base, ref view_field)| {
                    targets.iter().any(|target| places_overlap(base, view_field, target))
                        && view_covers_write(view, block.id, index, &introductions, &dom, &live_at_write)
                });
            if covered {
                let (_, _, name, verb, _) = &conflicts[0];
                return Err(format!("cannot {verb} '{name}' while a view binding of it may still be read"));
            }
        }
        if terminator_releases_conflict(block, &release_inputs, &view_borrows, &introductions, &dom, &live_out) {
            let (_, _, name, verb, _) = &conflicts[0];
            return Err(format!("cannot {verb} '{name}' while a view binding of it may still be read"));
        }
    }
    Ok(())
}

