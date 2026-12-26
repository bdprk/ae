//! Typed AST, statement/expression IR, and generic/trait metadata.
//!
//! Some payload fields (source positions, C-only flags) are consumed by
//! lowering only on the variants that trap or diagnose; the rest stay on the
//! tree until the Phase 3 HIR cutover.
#![allow(dead_code)]

mod expr;
mod generics;
mod stmt;

pub(super) use expr::*;
pub(super) use generics::*;
pub(super) use stmt::*;
