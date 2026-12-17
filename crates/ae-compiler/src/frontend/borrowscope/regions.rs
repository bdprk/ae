use std::collections::HashMap;
use crate::frontend::*;
use crate::frontend::cfg::{CfgBlock, CfgFunction, CfgTerminator};
use crate::frontend::movewalk::{expr_reads, statement_move_effects, statement_reads, walk_expr, walk_statement, MoveTracker};
use super::MutSigs;

pub(super) fn views_by_base(view_borrows: &[(usize, usize, Option<String>)]) -> HashMap<usize, Vec<usize>> {
    let mut by_base: HashMap<usize, Vec<usize>> = HashMap::new();
    for &(view, base, _) in view_borrows {
        by_base.entry(base).or_default().push(view);
    }
    by_base
}

// The evaluation-order release walk (M2.5): the language pins left-to-right
// operand and argument evaluation (current-language.md), and every backend
// hoists subexpressions in that order, so a view read BEFORE a mut call in
// the same statement sees the bytes intact while a read AFTER the call sees
// the released bytes — the ordered conflict this tracker reports. The
// released bases also join the statement's write targets, because the
// callee may write any field of the borrowed struct.
/// The inputs every release walk shares: the signature table (a direct call
/// names a function id, a function-value call a signature id), the declared
/// views by base slot, and the compilation whose signature intern table a
/// function-value call's id indexes.
pub(super) struct ReleaseInputs<'a> {
    pub(super) mut_sigs: &'a MutSigs,
    pub(super) views_by_base: &'a HashMap<usize, Vec<usize>>,
    pub(super) ctx: &'a CompileContext,
}

struct ReleaseTracker<'a> {
    inputs: &'a ReleaseInputs<'a>,
    // The view slots a release killed (a later read of one is a violation)
    // and the base slots released (they join the statement's write targets).
    released_views: std::collections::HashSet<usize>,
    released_bases: std::collections::HashSet<usize>,
    violated: Option<usize>,
}

impl MoveTracker for ReleaseTracker<'_> {
    fn read(&mut self, id: usize) -> Option<usize> {
        if self.released_views.contains(&id) { self.violated = Some(id); }
        self.violated
    }
    fn fn_sig(&self, sig: usize) -> Option<(Vec<Type>, Type)> { self.inputs.ctx.fn_sig_checked(sig) }
    fn consume(&mut self, _id: usize) -> Option<usize> { self.violated }
    fn mark(&mut self, _id: usize) {}
    fn revive(&mut self, _id: usize) {}
    fn mut_release(&mut self, sig: usize, position: usize, slot: usize) {
        if self.inputs.mut_sigs.get(&sig).is_some_and(|positions| positions.contains(&position)) {
            self.release_borrowed_base(slot);
        }
    }
    fn release_borrowed_base(&mut self, slot: usize) {
        if let Some(views) = self.inputs.views_by_base.get(&slot) {
            self.released_views.extend(views.iter().copied());
            self.released_bases.insert(slot);
        }
    }
}

// The ordered walk over one statement: the released bases (mut lending call
// arguments in evaluation order) and the first view read after a release.
pub(super) struct OrderedReleases {
    pub(super) released: std::collections::HashSet<usize>,
    pub(super) violated: Option<usize>,
}

pub(super) fn statement_releases(statement: &Statement, inputs: &ReleaseInputs<'_>) -> OrderedReleases {
    let mut tracker = ReleaseTracker { inputs, released_views: std::collections::HashSet::new(), released_bases: std::collections::HashSet::new(), violated: None };
    let violated = walk_statement(statement, &mut tracker);
    OrderedReleases { released: tracker.released_bases, violated }
}

// A mut call in the block's terminator (an `if`/`while` condition, a
// `return`'s or `exit`'s expression) releases at the block's end: nothing
// else in this block runs after it, so the views it kills are exactly the
// ones some successor may still read. True when a released view is read in
// a successor (live_out) or the ordered walk caught a same-expression read
// after the release.
pub(super) fn terminator_releases_conflict(
    block: &CfgBlock,
    inputs: &ReleaseInputs<'_>,
    view_borrows: &[(usize, usize, Option<String>)],
    introductions: &HashMap<usize, (usize, usize)>,
    dom: &[std::collections::HashSet<usize>],
    live_out: &std::collections::HashSet<usize>,
) -> bool {
    let expr = match &block.terminator {
        CfgTerminator::Branch(cond, ..) => cond,
        CfgTerminator::Return(expr) | CfgTerminator::Exit(expr) => expr,
        _ => return false,
    };
    let mut tracker = ReleaseTracker { inputs, released_views: std::collections::HashSet::new(), released_bases: std::collections::HashSet::new(), violated: None };
    if walk_expr(expr, &mut tracker).is_some() { return true; }
    let released = tracker.released_bases;
    if released.is_empty() { return false; }
    view_borrows.iter().any(|&(view, base, _)| {
        released.contains(&base)
            && view_covers_write(view, block.id, block.statements.len(), introductions, dom, live_out)
    })
}

// The view borrows one statement introduces: `let v = slice_view(base, ..)`
// and `let cur = tokens(base, ..)` bind a view of the base slot. The base of
// a field view (`slice_view(p.name, ..)`) is the struct itself, at the
// granularity the parser's registers use (ADR-52). The view's place is the
// base variable with the viewed field, when the base is a struct
// (`slice_view(p.name, ..)` views the place `p.name`).
pub(super) fn view_borrow_introduced(statement: &Statement) -> Option<(usize, usize, Option<String>)> {
    match statement {
        Statement::Declare(view, Expr::SliceView(base, field, ..)) => Some((*view, *base, field.clone())),
        Statement::Declare(view, Expr::Tokens(base, field, ..)) => Some((*view, *base, field.clone())),
        _ => None,
    }
}

// A target place: the base slot with the written field, None for a
// whole-variable write or a move (both re-home every field's bytes).
type Place = (usize, Option<String>);

// The places one statement releases or re-homes.
pub(super) fn statement_targets(statement: &Statement) -> std::collections::HashSet<Place> {
    let mut targets = std::collections::HashSet::new();
    if let Some(written) = writes_slot(statement) { targets.insert((written, None)); }
    if let Statement::FieldStore(id, path, ..) = statement {
        // A field write releases the written field's bytes only. A nested
        // path keys on its first segment: the whole root field's storage is
        // what a view of it may observe.
        targets.remove(&(id.to_owned(), None));
        if let Some((first, _)) = path.first() {
            targets.insert((*id, Some(first.clone())));
        }
        if let Statement::FieldStore(_, _, _, _, _, Some(field_move)) = statement
            && let Some((first, _)) = field_move.path.first()
        {
            targets.insert((field_move.source, Some(first.clone())));
        }
    }
    if let Statement::AssignFromField { field_move, .. } = statement
        && let Some((first, _)) = field_move.path.first()
    {
        targets.insert((field_move.source, Some(first.clone())));
    }
    targets.extend(statement_move_effects(statement).moved.into_iter().map(|id| (id, None)));
    targets
}

// A view covers a target place when the places overlap: the same base, and
// the target is the whole variable or the very field the view reads. A
// whole-variable view (a plain string base) overlaps every write to it.
pub(super) fn places_overlap(base: usize, view_field: &Option<String>, target: &Place) -> bool {
    let &(tbase, ref tfield) = target;
    tbase == base && (tfield.is_none() || *view_field == *tfield)
}

// A write conflicts with a view only when the view was introduced BEFORE the
// write on every path to it — the introduction dominates the write — and the
// view may still be read later. A view created after the write looks at the
// new bytes, never at the ones the write releases; a write is not on the
// path from an introduction to a read unless the introduction dominates it,
// because a read without a dominating introduction is a definite-assignment
// rejection the parser already makes.
pub(super) fn view_covers_write(
    view: usize,
    write_block: usize,
    write_index: usize,
    introductions: &HashMap<usize, (usize, usize)>,
    dom: &[std::collections::HashSet<usize>],
    live_at_write: &std::collections::HashSet<usize>,
) -> bool {
    if !live_at_write.contains(&view) { return false; }
    match introductions.get(&view) {
        Some(&(intro_block, intro_index)) if intro_block == write_block => intro_index < write_index,
        Some(&(intro_block, _)) => dom[write_block].contains(&intro_block),
        None => false,
    }
}

pub(super) struct BorrowRegions;

impl BorrowRegions {
    pub(super) fn run(function: &CfgFunction, mut_sigs: &MutSigs, ctx: &CompileContext) -> Result<(), String> {
        // The whole-statement borrows keep their union-meet regions: a
        // borrow is live on entry to a block if ANY incoming path keeps it
        // live, because a scope encloses both branch paths.
        let scope_regions = ScopeRegions::compute(function);
        // The view borrows get NLL regions: backwards liveness of the view
        // slot, which never dies by assignment (views are declare-only), so
        // a view is live exactly where some later path may still read it.
        let view_borrows: Vec<(usize, usize, Option<String>)> = function.blocks.iter()
            .flat_map(|block| block.statements.iter())
            .filter_map(view_borrow_introduced)
            .collect();
        let nll = NllRegions::compute(function, &view_borrows);
        let introductions: HashMap<usize, (usize, usize)> = function.blocks.iter()
            .flat_map(|block| {
                block.statements.iter().enumerate()
                    .filter_map(|(index, statement)| view_borrow_introduced(statement).map(|(view, _, _)| (view, (block.id, index))))
            })
            .collect();
        let dom = dominators(function);
        let views_by_base = views_by_base(&view_borrows);
    let release_inputs = ReleaseInputs { mut_sigs, views_by_base: &views_by_base, ctx };

        // Write-through-borrow verification: a statement that writes a slot
        // must not run inside a region covering that slot. The parser
        // enforces this with its registers (the strict scope rule); the
        // regions computed here must cover the same writes and more.
        for block in &function.blocks {
            // View slots read later in this block, by statement index:
            // suffix[i] holds the views read by statements i..end and by
            // the terminator, so a write at statement i conflicts with
            // suffix[i + 1] — the write's own right side reads first.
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

            let scope_live = &scope_regions.live_in[block.id];
            // Views live on entry to any successor: reads later on paths
            // that leave this block before it ends.
            let live_out: std::collections::HashSet<usize> = successors(function, block.id)
                .iter()
                .flat_map(|succ| nll.live_in.get(succ).into_iter().flatten().copied())
                .collect();
            for (index, statement) in block.statements.iter().enumerate() {
                let mut targets = statement_targets(statement);
                let ordered_conflict = statement_releases(statement, &release_inputs);
                if ordered_conflict.violated.is_some() {
                    return Err(format!(
                        "internal: fn #{} block {} reads a view after a mut call released it; the parser's borrow registers and the ordered release walk disagree",
                        function.id, block.id
                    ));
                }
                targets.extend(ordered_conflict.released.iter().map(|base| (*base, None)));
                if targets.is_empty() { continue; }
                // The strict rule the parser enforces: no write inside a
                // scope region. The borrow's granularity is the variable
                // (ADR-52), so any touched place of the variable counts.
                let touched_vars: std::collections::HashSet<usize> = targets.iter().map(|(base, _)| *base).collect();
                for base in &touched_vars {
                    if scope_live.contains(base) {
                        return Err(format!(
                            "internal: fn #{} block {} writes v{} while its scope borrow region is live; the parser's borrow registers and the CFG regions disagree",
                            function.id, block.id, base
                        ));
                    }
                }
                // The L1/L2 rule computed here: no write or move while a
                // view of an overlapping place may still be read later on
                // some path — for a view whose introduction dominates the
                // statement. A view created after the statement looks at the
                // new bytes.
                let mut live_at_write = suffix[index + 1].clone();
                live_at_write.extend(&live_out);
                let covering: Vec<&(usize, usize, Option<String>)> = view_borrows.iter()
                    .filter(|&&(view, base, ref view_field)| {
                        targets.iter().any(|target| places_overlap(base, view_field, target))
                            && view_covers_write(view, block.id, index, &introductions, &dom, &live_at_write)
                    })
                    .collect();
                if let Some(&(view, base, _)) = covering.first() {
                    return Err(format!(
                        "internal: fn #{} block {} touches v{} while its view v{} may still be read; the parser's move rules and the NLL regions disagree",
                        function.id, block.id, base, view
                    ));
                }
            }
            if terminator_releases_conflict(block, &release_inputs, &view_borrows, &introductions, &dom, &live_out) {
                return Err(format!(
                    "internal: fn #{} block {} releases a view through a terminator mut call that a successor may still read; the parser's borrow registers and the ordered release walk disagree",
                    function.id, block.id
                ));
            }
        }
        Ok(())
    }
}

// Whole-statement borrows: per-block live-on-entry sets, to a fixed point
// with union meets. Only `for` containers, token-loop bases, and match
// subjects take part — the borrows whose extent the tree's own shape fixes.
pub(super) struct ScopeRegions {
    pub(super) live_in: Vec<std::collections::HashSet<usize>>,
}

impl ScopeRegions {
    pub(super) fn compute(function: &CfgFunction) -> ScopeRegions {
        let mut live_in: Vec<std::collections::HashSet<usize>> = vec![std::collections::HashSet::new(); function.blocks.len()];
        let mut queue: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
        let mut in_queue = vec![false; function.blocks.len()];
        queue.push_back(0);
        in_queue[0] = true;
        while let Some(block_id) = queue.pop_front() {
            in_queue[block_id] = false;
            let mut state = live_in[block_id].clone();
            for statement in &function.blocks[block_id].statements {
                introduce_borrows(statement, &mut state);
            }
            // The terminator carries no introduction of its own: a return's
            // expression may read a borrowed base, but the region already
            // covers the block, and this walk is over introductions only.
            let exit_state = state;
            if exit_state != live_in[block_id] {
                live_in[block_id] = exit_state.clone();
                for succ in successors(function, block_id) {
                    let merged = &mut live_in[succ];
                    let before = merged.len();
                    merged.extend(exit_state.iter());
                    if merged.len() != before && !in_queue[succ] {
                        queue.push_back(succ);
                        in_queue[succ] = true;
                    }
                }
            }
        }
        ScopeRegions { live_in }
    }
}

// NLL regions for view borrows: the blocks where a view slot may still be
// read. Views are declare-only, so backwards liveness has no kills — a view
// is live on entry to a block if the block reads it or some successor does.
pub(super) struct NllRegions {
    // Block id -> view slots live on ENTRY (read later on some path).
    pub(super) live_in: HashMap<usize, std::collections::HashSet<usize>>,
}

impl NllRegions {
    pub(super) fn compute(function: &CfgFunction, view_borrows: &[(usize, usize, Option<String>)]) -> NllRegions {
        let views: std::collections::HashSet<usize> = view_borrows.iter().map(|&(view, _, _)| view).collect();
        let mut live_in: Vec<std::collections::HashSet<usize>> = vec![std::collections::HashSet::new(); function.blocks.len()];
        let mut changed = true;
        let mut rounds = function.blocks.len() + 1;
        while changed && rounds > 0 {
            rounds -= 1;
            changed = false;
            // Reverse order converges faster along forward edges; the
            // rounds bound guards against a lowering bug, not the limit.
            for block in function.blocks.iter().rev() {
                let mut state = std::collections::HashSet::new();
                for statement in &block.statements {
                    state.extend(statement_reads(statement).into_iter().filter(|id| views.contains(id)));
                }
                match &block.terminator {
                    CfgTerminator::Return(expr) | CfgTerminator::Exit(expr) => state.extend(expr_reads(expr).into_iter().filter(|id| views.contains(id))),
                    CfgTerminator::Branch(cond, ..) => state.extend(expr_reads(cond).into_iter().filter(|id| views.contains(id))),
                    _ => {}
                }
                for succ in successors(function, block.id) {
                    state.extend(live_in[succ].iter());
                }
                if state != live_in[block.id] {
                    live_in[block.id] = state;
                    changed = true;
                }
            }
        }
        let by_id = function.blocks.iter().map(|block| (block.id, live_in[block.id].clone())).collect();
        NllRegions { live_in: by_id }
    }
}

pub(super) fn successors(function: &CfgFunction, block_id: usize) -> Vec<usize> {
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

// The dominators of every block: block b's dominator set is {b} plus the
// blocks every path from the entry passes through. The iterative algorithm
// over the CFG's small block counts is plenty. Unreachable blocks keep the
// full set — nothing dominates them meaningfully and nothing reaches them.
pub(super) fn dominators(function: &CfgFunction) -> Vec<std::collections::HashSet<usize>> {
    let count = function.blocks.len();
    let mut preds = vec![Vec::new(); count];
    for block in function.blocks.iter() {
        for succ in successors(function, block.id) {
            if succ < count { preds[succ].push(block.id); }
        }
    }
    let full: std::collections::HashSet<usize> = (0..count).collect();
    let mut dom: Vec<std::collections::HashSet<usize>> = vec![full.clone(); count];
    if count > 0 {
        dom[0] = std::collections::HashSet::from([0]);
        let mut changed = true;
        while changed {
            changed = false;
            for id in 1..count {
                let reachable_preds: Vec<usize> = preds[id].iter().copied()
                    .filter(|pred| *pred == 0 || dom[*pred].contains(&0))
                    .collect();
                let Some(first) = reachable_preds.first() else { continue };
                let mut merged = dom[*first].clone();
                for pred in reachable_preds.iter().skip(1) {
                    merged = merged.intersection(&dom[*pred]).copied().collect();
                }
                merged.insert(id);
                if merged != dom[id] {
                    dom[id] = merged;
                    changed = true;
                }
            }
        }
    }
    dom
}

// A persistent borrow's base variable: loops borrow containers, token loops
// borrow their base, match borrows its subject. View borrows take the NLL
// path above, not the scope regions.
fn introduce_borrows(statement: &Statement, live: &mut std::collections::HashSet<usize>) {
    match statement {
        Statement::For(_, container, ..) => { live.insert(*container); }
        Statement::ForTokens(cursor, ..) => { live.insert(*cursor); }
        Statement::Match(subject, ..) => { live.insert(*subject); }
        // A payload binding (M2.3) borrows from the subject: views and
        // borrows read the enum, so its region covers the arm's block.
        Statement::BindPayload(_, subject, ..) => { live.insert(*subject); }
        _ => {}
    }
}

// The slot a statement writes, when it writes one directly: assignments,
// field stores through the owner, container pushes/stores/pops, and sorts —
// the same set the parser's registers protect.
fn writes_slot(statement: &Statement) -> Option<usize> {
    match statement {
        Statement::Assign(id, ..) => Some(*id),
        Statement::AssignFromField { dest, .. } => Some(*dest),
        Statement::FieldStore(id, ..) => Some(*id),
        Statement::StrVecPush(id, ..) | Statement::GVecPush(id, ..) => Some(*id),
        Statement::StrVecPop(id, ..) | Statement::GVecPop(id, ..) => Some(*id),
        Statement::StrVecStore(id, ..) | Statement::GVecStore(id, ..) | Statement::SliceStore(id, ..) => Some(*id),
        Statement::Sort(id, ..) | Statement::Reverse(id, ..) => Some(*id),
        // A vector-field operation writes the owning struct's field: the root
        // slot is what a live borrow of the struct protects.
        Statement::VecPushField(id, ..) | Statement::VecPopField(id, ..) | Statement::VecStoreField(id, ..) | Statement::VecSortField(id, ..) => Some(*id),
        Statement::MapPut(place, ..) => Some(place.slot()),
        // ADR-0250: a field move writes the source place, so a live view of
        // the source struct conflicts even though only one field moves.
        Statement::DeclareFromField { field_move: FieldMove { source, .. }, .. }
        | Statement::ReturnField { field_move: FieldMove { source, .. }, .. } => Some(*source),
        // ADR-0250 vector rung: the element move writes the source vector's
        // element slot, so a live view of the vector conflicts.
        Statement::DeclareFromElement { element_move, .. } => Some(element_move.source),
        _ => None,
    }
}

