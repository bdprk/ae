//! Closure literal parsing, capture analysis, and environment materialization.
mod env;
mod lower;
mod walk;

use super::*;

// order, or a zero-parameter function value keyed by its interned signature.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum SpawnedThread {
    // The context's leading fields, in order: the value captures (moved) and
    // the borrow captures (read-only views/refs the join keeps alive).
    Closure { fn_id: usize, captures: Vec<Type>, borrows: Vec<(usize, Type)>, ret: Type },
    FnValue { sig: usize, ret: Type },
}
