//! Field-granular move/initialization analysis and NLL borrow checker on pure MIR (P3.3).
//!
//! Operates purely on [`Body`] without requiring `ae-compiler` or `TypeInterner`:
//! - Field-granular initialization & move dataflow across CFG merges and loops.
//! - NLL loan generation at `Rvalue::Ref`, flow-sensitive loan propagation,
//!   backward local liveness, conflict detection, and escaping-reference checks.

mod check;
mod elems;
mod init;
mod liveness;
mod loans;

use std::collections::BTreeSet;
use std::fmt;

use crate::analysis::Cfg;
use crate::ir::{BasicBlockId, Body, BorrowKind, LocalId, Place};

use check::{check_and_step_statement, check_and_step_terminator};
use elems::MovedElems;
use init::{LocalInitTree, PathInitState, compute_field_init_dataflow};
use liveness::{compute_block_stmt_liveness, compute_live_locals};
use loans::{collect_loans, compute_reaching_loans};

mod diagnostics;
pub use diagnostics::*;

/// Checks initialization, field-granular moves, NLL borrow conflicts, and escaping references
/// on a pure MIR [`Body`].
pub fn check_body(body: &Body) -> Result<(), Vec<BorrowError>> {
    if body.basic_blocks.is_empty() || body.locals.is_empty() {
        return Ok(());
    }

    let cfg = Cfg::compute(body);
    let init_entry = compute_field_init_dataflow(body, &cfg);
    let loans = collect_loans(body, &cfg);
    let reaching_entry = compute_reaching_loans(body, &cfg, &loans);
    let live_out = compute_live_locals(body, &cfg);

    let mut errors = Vec::new();
    let mut moved_elems = MovedElems::new();

    for &bb_id in &cfg.rpo {
        if !cfg.is_reachable(bb_id) {
            continue;
        }
        let idx = bb_id.index();
        let Some(bb) = body.basic_blocks.get(idx) else {
            continue;
        };

        let mut init_state = init_entry
            .get(idx)
            .cloned()
            .unwrap_or_else(|| vec![LocalInitTree::uniform(PathInitState::Uninit); body.locals.len()]);
        let mut reaching_state = reaching_entry
            .get(idx)
            .cloned()
            .unwrap_or_else(|| vec![BTreeSet::new(); body.locals.len()]);

        let stmt_live_before = compute_block_stmt_liveness(
            bb,
            body.locals.len(),
            live_out.get(idx).cloned().unwrap_or_default(),
        );

        for (stmt_idx, stmt) in bb.statements.iter().enumerate() {
            let loc = Location::new(bb_id, stmt_idx);
            let live_before = stmt_live_before.get(stmt_idx).cloned().unwrap_or_default();

            check_and_step_statement(
                body,
                &stmt.kind,
                loc,
                &loans,
                &live_before,
                &mut init_state,
                &mut reaching_state,
                &mut moved_elems,
                &mut errors,
            );
        }

        if let Some(term) = &bb.terminator {
            let term_loc = Location::new(bb_id, bb.statements.len());
            let live_before = stmt_live_before
                .get(bb.statements.len())
                .cloned()
                .unwrap_or_default();

            check_and_step_terminator(
                body,
                &term.kind,
                term_loc,
                &loans,
                &live_before,
                &mut init_state,
                &mut reaching_state,
                &mut moved_elems,
                &mut errors,
            );
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}
