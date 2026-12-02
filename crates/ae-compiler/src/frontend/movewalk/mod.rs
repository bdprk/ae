//! CFG-level move verification (M2.5) and shared statement/expression walk.
mod dataflow;
mod expr;
mod stmt;
#[cfg(test)]
mod tests;

use super::*;

pub(super) use dataflow::verify_program_moves;
pub(super) use expr::walk_expr;
pub(super) use stmt::walk_statement;

pub(super) trait MoveTracker {
    fn read(&mut self, id: usize) -> Option<usize>;
    fn consume(&mut self, id: usize) -> Option<usize>;
    fn mark(&mut self, id: usize);
    fn revive(&mut self, id: usize);
    // A call argument that lends its slot mutably: the callee may write any
    // field, so this releases the viewed bytes of the slot at this point in
    // evaluation order (M2.5). The default no-op keeps the move walkers
    // unchanged; the borrow adjudication is the consumer.
    fn mut_release(&mut self, _sig: usize, _position: usize, _slot: usize) {}
    fn release_borrowed_base(&mut self, _slot: usize) {}
    fn fn_sig(&self, _sig: usize) -> Option<(Vec<Type>, Type)> { None }
    fn is_owned(&self, ty: Type) -> bool { ty.owned() }
}

// Checks every read against the moved set; a violation is the id returned.
// happen (moves first: a statement's right side evaluates before its slot is
// written).
#[derive(Debug, Default)]
pub(super) struct MoveEffects {
    pub(super) moved: Vec<usize>,
    pub(super) revived: Vec<usize>,
}

// Records every slot a walk READS, in evaluation order — the M2.5 L1
// groundwork the NLL borrow regions need: a view's borrow region dies after
// its last read, and last reads are exactly the reads this tracker collects.
struct Reads(std::cell::RefCell<Vec<usize>>);

impl MoveTracker for Reads {
    fn read(&mut self, id: usize) -> Option<usize> { self.0.borrow_mut().push(id); None }
    fn consume(&mut self, id: usize) -> Option<usize> { self.0.borrow_mut().push(id); None }
    fn mark(&mut self, id: usize) { self.0.borrow_mut().push(id); }
    fn revive(&mut self, _id: usize) {}
}

// The slots one statement reads, in evaluation order. A by-value argument of
// an owned type appears as a read (consume) — the caller decides whether a
// read counts as a use for its analysis.
pub(super) fn statement_reads(statement: &Statement) -> Vec<usize> {
    let mut tracker = Reads(std::cell::RefCell::new(Vec::new()));
    let _ = walk_statement(statement, &mut tracker);
    tracker.0.into_inner()
}

// The slots one expression reads, in evaluation order — for terminators,
// whose shapes are expressions the statement walk does not cover.
pub(super) fn expr_reads(expr: &Expr) -> Vec<usize> {
    let mut tracker = Reads(std::cell::RefCell::new(Vec::new()));
    let _ = walk_expr(expr, &mut tracker);
    tracker.0.into_inner()
}

// Collects the events instead of checking them.
struct Recorded(MoveEffects);

impl MoveTracker for Recorded {
    fn read(&mut self, _id: usize) -> Option<usize> { None }
    fn consume(&mut self, id: usize) -> Option<usize> {
        if !self.0.moved.contains(&id) { self.0.moved.push(id); }
        None
    }
    fn mark(&mut self, id: usize) {
        if !self.0.moved.contains(&id) { self.0.moved.push(id); }
    }
    fn revive(&mut self, id: usize) { self.0.revived.push(id); }
}

// The slots a statement consumes by value and the slots it re-initializes.
// Callers that hand this a control statement get the effects of its nested
// lists in reading order; the MIR block graph has lowered those already, so
// the drop pass only asks this about the flat statements in a block.
pub(super) fn statement_move_effects(statement: &Statement) -> MoveEffects {
    let mut recorder = Recorded(MoveEffects::default());
    let _ = walk_statement(statement, &mut recorder);
    if std::env::var_os("AE_DROP_DEBUG").is_some() { eprintln!("DEBUG effects for {:?} = {:?}", format!("{statement:?}").chars().take(40).collect::<String>(), recorder.0); }
    recorder.0
}

// Walk a statement: reads are checked against the moved set, moves insert
// into it. Returns the id of a variable read after its move, if any.
