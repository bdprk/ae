use crate::frontend::*;
use super::expr::{walk_expr, walk_moving_expr};
use super::MoveTracker;

pub(in crate::frontend) fn walk_statement(statement: &Statement, moved: &mut dyn MoveTracker) -> Option<usize> {
    match statement {
        // A return's expression is a moving position: an owned variable in it
        // is consumed by the return.
        Statement::Return(expr, _) => walk_moving_expr(expr, moved),
        // ADR-0250 return-position field move: the leaf read touches its
        // source (which stays live for the remaining fields), not a whole
        // variable move.
        Statement::ReturnField { value: expr, .. } => walk_expr(expr, moved),
        // A declaration writes a fresh slot: the binding holds a value again,
        // even when the declaration re-runs on every iteration of a loop. The
        // init is a moving position — `let t = s;` consumes s.
        Statement::Declare(id, expr) => {
            let violation = walk_moving_expr(expr, moved);
            if violation.is_none() { moved.revive(*id); }
            violation
        }
        // ADR-0250 rung 2: the field read is a read of the source binding;
        // the codegen forfeits only that field, so the source's whole release
        // stays and is a no-op for the zeroed field. Disjoint Copy fields
        // remain valid; the parser tracks the partial move separately.
        Statement::DeclareFromField { dest: id, value: expr, .. } => {
            let violation = walk_expr(expr, moved);
            if violation.is_none() {
                moved.revive(*id);
            }
            violation
        }
        // ADR-0250 vector rung: the element read touches the source vector
        // (which stays live) and the index; only the moved slot is forfeit,
        // so the source's release still runs and skips the zeroed element.
        Statement::DeclareFromElement { dest: id, element_move, .. } => {
            if let Some(violation) = moved.read(element_move.source) { return Some(violation); }
            let violation = walk_expr(&element_move.index, moved);
            if violation.is_none() {
                moved.revive(*id);
            }
            violation
        }
        Statement::Assign(id, expr, _, _, _) => {
            // The right side evaluates first, then the slot is overwritten —
            // a re-assignment clears the slot's moved state. The right side
            // is a moving position — `t = s;` consumes s.
            if let Some(violation) = walk_moving_expr(expr, moved) { return Some(violation); }
            moved.revive(*id);
            None
        }
        // ADR-0250 assignment rung: the field read touches the source (which
        // stays live for its remaining fields, so it is not a whole move);
        // the destination is overwritten and holds a fresh value again.
        Statement::AssignFromField { dest, value: expr, .. } => {
            let violation = walk_expr(expr, moved);
            if violation.is_none() {
                moved.revive(*dest);
            }
            violation
        }
        Statement::Array(id, values, _) => {
            // Every element walks even after a clean one: `?` here would
            // abandon the rest of the list on the first None.
            let mut violation = None;
            for v in values {
                if let Some(found) = walk_expr(v, moved) { violation = Some(found); }
            }
            moved.revive(*id);
            violation
        }
        Statement::Store(_, _, index, value, ..) => {
            if let Some(violation) = walk_expr(index, moved) { return Some(violation); }
            if let Some(violation) = walk_expr(value, moved) { return Some(violation); }
            None
        }
        Statement::StrVecPush(_, value, ..) | Statement::GVecPush(_, value, ..) => walk_expr(value, moved),
        Statement::VecInsert(_, index, value, ..) => {
            if let Some(violation) = walk_expr(index, moved) { return Some(violation); }
            walk_expr(value, moved)
        }
        Statement::VecRemoveAt(_, index, ..) => walk_expr(index, moved),
        Statement::VecPushField(_, _, _, value, ..) => walk_expr(value, moved),
        Statement::VecStoreField(_, _, _, index, value, ..) => {
            if let Some(violation) = walk_expr(index, moved) { return Some(violation); }
            walk_expr(value, moved)
        }
        Statement::VecPopField(..) | Statement::VecSortField(..) => None,
        Statement::Sort(..) | Statement::Reverse(..) | Statement::StrVecPop(..) | Statement::GVecPop(..) => None,
        Statement::VecSwap(_, _, first, second, ..) => {
            // The two indices are i64 reads; no ownership moves.
            if let Some(violation) = walk_expr(first, moved) { return Some(violation); }
            walk_expr(second, moved)
        }
        Statement::StrVecStore(_, index, value, ..) | Statement::GVecStore(_, index, value, ..) | Statement::SliceStore(_, index, value, ..) => {
            if let Some(violation) = walk_expr(index, moved) { return Some(violation); }
            if let Some(violation) = walk_expr(value, moved) { return Some(violation); }
            None
        }
        Statement::FieldStore(_, _, _, value, _, _) => walk_moving_expr(value, moved),
        Statement::Print(printed) => match printed {
            Printed::Expr(e) => walk_expr(e, moved),
            Printed::Text(_) => None,
        },
        Statement::Assert(cond, ..) => walk_expr(cond, moved),
        Statement::If(cond, yes, no) => {
            if let Some(violation) = walk_expr(cond, moved) { return Some(violation); }
            if let Some(violation) = walk_statements_reads(yes, moved) { return Some(violation); }
            if let Some(violation) = walk_statements_reads(no, moved) { return Some(violation); }
            None
        }
        Statement::While(cond, body) => {
            if let Some(violation) = walk_expr(cond, moved) { return Some(violation); }
            if let Some(violation) = walk_statements_reads(body, moved) { return Some(violation); }
            None
        }
        // Loop containers and match subjects are borrowed for their whole
        // statement. MIR tracks the loan, so this walk only records a read.
        Statement::For(_, container, body, ..) => {
            if let Some(violation) = moved.read(*container) { return Some(violation); }
            if let Some(violation) = walk_statements_reads(body, moved) { return Some(violation); }
            None
        }
        Statement::ForTokens(cursor, element, body, ..) => {
            if let Some(violation) = moved.read(*cursor) { return Some(violation); }
            moved.revive(*element);
            if let Some(violation) = walk_statements_reads(body, moved) { return Some(violation); }
            None
        }
        Statement::Match(subject, _, arms) => {
            if let Some(violation) = moved.read(*subject) { return Some(violation); }
            for arm in arms {
                if let Some(violation) = walk_statements_reads(&arm.body, moved) { return Some(violation); }
            }
            None
        }
        // CFG-only (M2.3): a payload binding reads the subject it binds from,
        // and binds its own slot (a view, a borrow, or a copy — never a move
        // out of the subject).
        Statement::BindPayload(bid, subject, ..) => {
            if let Some(violation) = moved.read(*subject) { return Some(violation); }
            moved.revive(*bid);
            None
        }
        // Both operands walk even when the key walk finds nothing: `?` here
        // would treat the key's clean None as an early exit and abandon the
        // value's walk (the same truncation the Binary arm's failure log
        // entry documents).
        Statement::ResetTokens(cursor, iteration) => {
            let violation = moved.read(*cursor);
            moved.revive(*iteration);
            violation
        }
        Statement::AdvanceTokens(source, cursor, element, advanced) => {
            // Iterator state borrows the same text as the source cursor.
            // Keep that loan live on every loop back edge.
            let source_violation = moved.read(*source);
            let violation = moved.read(*cursor);
            moved.revive(*element);
            moved.revive(*advanced);
            source_violation.or(violation)
        }
        Statement::TakePropagationPayload(subject, _, _, _, binding) => {
            let violation = moved.read(*subject);
            moved.mark(*subject);
            if let Some((id, _)) = binding { moved.revive(*id); }
            violation
        }
        Statement::MapPut(_, key, value, ..) => {
            let key_walk = walk_expr(key, moved);
            let value_walk = walk_expr(value, moved);
            key_walk.or(value_walk)
        }
        // `?` binds its Ok payload in the slot the statement declared; the
        // releases it carries belong to the error path, which leaves the
        // function, so they say nothing about the continuing path.
        Statement::Propagate(expr, _, _, binding, _, _) => {
            // The binding revives even when the value walk is clean: `?` on
            // the walk returned the arm's None outright, the revive never
            // ran, the drop pass saw the bound slot as Uninit, and the
            // error-path release of the payload was elided — a real leak the
            // ASan CI run caught in copy_notes.ae (the third `?`-truncation
            // site; see the failure log).
            let violation = walk_expr(expr, moved);
            if let Some((id, _)) = binding { moved.revive(*id); }
            violation
        }
        Statement::Exit(code, _) => walk_expr(code, moved),
        Statement::Break | Statement::Continue(_) => None,
        // Scope-end releases sit where the storage left scope; the parser
        // makes any later read unrepresentable, so they add nothing here.
        Statement::Frees(_) => None,
        // An `unsafe` block lowers transparently into the CFG, but the walk
        // stays complete for any caller that hands it the raw tree.
        Statement::Unsafe(inner) | Statement::Defer(inner) => walk_statements_reads(inner, moved),
        // A pointer write reads the pointer variable; the value is written
        // into untracked storage, so the right side is a plain read (M2.12
        // slice 3 — non-owned pointees only).
        Statement::PtrStore(id, value, ..) => {
            if let Some(violation) = moved.read(*id) { return Some(violation); }
            walk_expr(value, moved)
        }
        // An atomic store reads the handle and the value; copy semantics
        // mean neither side moves (spec/concurrency.md §8).
        Statement::AtomicStore(handle, value) | Statement::SharedSet(handle, value, _) => {
            if let Some(violation) = walk_expr(handle, moved) { return Some(violation); }
            if let Some(violation) = walk_expr(value, moved) { return Some(violation); }
            None
        }
        Statement::ChanClose(handle) => walk_expr(handle, moved),
        Statement::TaskSpawn(ex, slots, callable, ..) | Statement::ScopeSpawn(ex, slots, callable, ..) | Statement::PoolSpawn(ex, slots, callable, ..) => {
            if let Some(v) = walk_expr(ex, moved) { return Some(v); }
            for s in slots { if let Some(v) = walk_expr(s, moved) { return Some(v); } }
            walk_expr(callable, moved)
        }
        Statement::TaskYield => None,
        Statement::LoopBorrow(_, container, ..) => walk_expr(container, moved),
        Statement::LoopRelease(_) => None,
    }
}

// Statements inside a lowered arm: the arm's body runs after the branch, so
// its reads apply to the current state. Arms that move and continue are the
// join's business (the walk handles them through the graph), so this walk
// checks reads and records moves in the same state the block walk carries —
// a simplification the fixed point corrects for loops.
fn walk_statements_reads(statements: &[Statement], moved: &mut dyn MoveTracker) -> Option<usize> {
    // A statement without a violation returns None — the normal case — so
    // the loop must keep walking, not `?`-return at the first one.
    for statement in statements {
        if let Some(violation) = walk_statement(statement, moved) { return Some(violation); }
    }
    None
}

