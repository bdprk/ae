//! Pure MIR optimization passes (P3.1/P3.2).
//!
//! Includes unreachable-block pruning with `BasicBlockId` compaction,
//! trivial `Goto` jump-chain compression, local constant folding /
//! propagation, and sound local copy propagation / dead-temp elimination.
//! Every pass preserves `ae_mir::validate`.

mod cfg_simplify;
mod const_fold;
mod copy_prop;
mod cse;
mod dce;
pub mod inline;
mod jump_thread;
pub mod prune_funcs;

use crate::ir::Body;

pub use cfg_simplify::{compress_goto_chains, prune_unreachable_blocks, simplify_switches};
pub(crate) use const_fold::eval_int_binop;
pub use const_fold::fold_constants_and_propagate;
pub use copy_prop::{eliminate_dead_temps, propagate_local_copies};
pub use cse::eliminate_common_subexpressions;
pub use dce::eliminate_dead_stores;
pub use inline::{InlineStats, inline_small_leaf_functions};
pub use jump_thread::{fold_constant_asserts, thread_conditional_jumps};
use jump_thread::thread_conditional_jumps_pass;
pub use prune_funcs::{PruneStats, prune_unreachable_functions};

/// Summary statistics produced by [`optimize_body`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OptStats {
    pub blocks_pruned: usize,
    pub jumps_threaded: usize,
    pub asserts_folded: usize,
    pub switches_simplified: usize,
    pub constants_folded: usize,
    pub algebraic_simplified: usize,
    pub cse_eliminated: usize,
    pub copies_propagated: usize,
    pub temps_eliminated: usize,
    pub dead_stores_removed: usize,
}

impl OptStats {
    pub fn total_changes(&self) -> usize {
        self.blocks_pruned
            + self.jumps_threaded
            + self.asserts_folded
            + self.switches_simplified
            + self.constants_folded
            + self.algebraic_simplified
            + self.cse_eliminated
            + self.copies_propagated
            + self.temps_eliminated
            + self.dead_stores_removed
    }
}

/// Runs local constant folding/propagation, local copy propagation, dead-temp
/// elimination, jump-chain compression, and unreachable-block pruning to a fixed
/// point while preserving `validate(body)`.
pub fn optimize_body(body: &mut Body) -> OptStats {
    let mut total = OptStats::default();
    if body.basic_blocks.is_empty() {
        return total;
    }

    for _ in 0..8 {
        let mut changed = false;

        let (folded, propagated) = fold_constants_and_propagate(body);
        if folded > 0 || propagated > 0 {
            total.constants_folded += folded;
            total.copies_propagated += propagated;
            changed = true;
        }

        let (algebraic, cse) = eliminate_common_subexpressions(body);
        if algebraic > 0 || cse > 0 {
            total.algebraic_simplified += algebraic;
            total.cse_eliminated += cse;
            changed = true;
        }

        let local_copies = propagate_local_copies(body);
        if local_copies > 0 {
            total.copies_propagated += local_copies;
            changed = true;
        }

        let dead_temps = eliminate_dead_temps(body);
        if dead_temps > 0 {
            total.temps_eliminated += dead_temps;
            changed = true;
        }

        let dead_stores = eliminate_dead_stores(body);
        if dead_stores > 0 {
            total.dead_stores_removed += dead_stores;
            changed = true;
        }

        let asserts = fold_constant_asserts(body);
        if asserts > 0 {
            total.asserts_folded += asserts;
            changed = true;
        }

        if body.basic_blocks.len() > 1 {
            let cond_threaded = thread_conditional_jumps_pass(body);
            if cond_threaded > 0 {
                total.jumps_threaded += cond_threaded;
                changed = true;
            }

            let threaded = compress_goto_chains(body);
            if threaded > 0 {
                total.jumps_threaded += threaded;
                changed = true;
            }

            let switches = simplify_switches(body);
            if switches > 0 {
                total.switches_simplified += switches;
                changed = true;
            }

            let pruned = prune_unreachable_blocks(body);
            if pruned > 0 {
                total.blocks_pruned += pruned;
                changed = true;
            }
        }

        if !changed {
            break;
        }
    }

    total
}
