//! Extract ordered statement effects after CFG fusion and drop elaboration.
//!
//! `prepare` groups a block's bindings by the statement that lowered them;
//! each becomes a validated MIR effect or stays on the tree fallback. Value
//! temporaries inside a statement form a `Seq` of `Step`s then the effect.

pub(in crate::frontend) use crate::frontend::{Kind, Type};
pub(in crate::frontend) use std::rc::Rc;

mod calls;
mod chains;
mod extract;
mod readers;
mod report;
mod str_ops;
mod values;

mod types;
pub(in crate::frontend) use types::*;
