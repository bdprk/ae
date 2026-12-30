//! Statement/expression move-effect walk used by drop elaboration.
//! This is not a borrow checker; `ae-mir::borrowck` is the authority.
mod expr;
mod stmt;
#[cfg(test)]
mod tests;

use super::*;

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

#[derive(Debug, Default)]
pub(super) struct MoveEffects {
    pub(super) moved: Vec<usize>,
    pub(super) revived: Vec<usize>,
}

#[cfg(test)]
struct Reads(std::cell::RefCell<Vec<usize>>);

#[cfg(test)]
impl MoveTracker for Reads {
    fn read(&mut self, id: usize) -> Option<usize> { self.0.borrow_mut().push(id); None }
    fn consume(&mut self, id: usize) -> Option<usize> { self.0.borrow_mut().push(id); None }
    fn mark(&mut self, id: usize) { self.0.borrow_mut().push(id); }
    fn revive(&mut self, _id: usize) {}
}

#[cfg(test)]
pub(super) fn expr_reads(expr: &Expr) -> Vec<usize> {
    let mut tracker = Reads(std::cell::RefCell::new(Vec::new()));
    let _ = expr::walk_expr(expr, &mut tracker);
    tracker.0.into_inner()
}

struct Recorded(MoveEffects);

/// An explicit assignment may read its target but must not transfer its
/// ownership into the RHS. Reuse the drop walk on this expression alone:
/// moves in earlier statements do not prevent reinitialization.
pub(super) fn consumes_target(rhs: &Expr, target: usize) -> bool {
    let mut recorder = Recorded(MoveEffects::default());
    expr::walk_moving_expr(rhs, &mut recorder);
    recorder.0.moved.contains(&target)
}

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
    let _ = stmt::walk_statement(statement, &mut recorder);
    if std::env::var_os("AE_DROP_DEBUG").is_some() { eprintln!("DEBUG effects for {:?} = {:?}", format!("{statement:?}").chars().take(40).collect::<String>(), recorder.0); }
    recorder.0
}
