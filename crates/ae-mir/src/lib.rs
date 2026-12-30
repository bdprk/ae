//! Mid-level Intermediate Representation (MIR) for the AE compiler (P3.1).
//!
//! This crate defines a pure CFG-based MIR independent of syntax and HIR.
//! It depends only on `ae-span` and `ae-ty`.

pub mod analysis;
pub mod borrowck;
pub mod eval;
pub mod fmt;
pub mod ir;
mod lower;
mod pipeline;
pub use lower::lower_thir;
pub use pipeline::{OptimizationScope, optimize_and_check, optimize_and_check_with};
pub mod opt;
pub mod validate;

pub use analysis::{Cfg, InitAnalysis, InitState, LivenessAnalysis};
pub use borrowck::{BorrowError, BorrowErrorKind, Loan, Location, check_body};
pub use eval::{
    BuiltinHost, DEFAULT_CALL_DEPTH_LIMIT, DEFAULT_STEP_LIMIT, HostAdapter, HostCall, MapKey,
    MirEvalError, MirValue, RejectHost, TokenCursor, eval_body, eval_body_with_limit, eval_module,
    eval_module_with_host, eval_module_with_limit,
};
pub use fmt::{format_body, format_ty};
pub use ir::{
    classify_cast,
    AggregateKind, AssertMessage, BasicBlockData, BasicBlockId, BinOp, Body, BorrowKind, CastKind,
    ConstFloat, ConstValue, Constant, DynReceiver, DynVtableInfo, DynVtableMethodInfo, LocalDecl,
    LocalId, LocalKind, MirProgram, Mutability, Operand, Place, ProgramMeta, ProjectionElem,
    Rvalue, Statement, StatementKind, SwitchTargets, Terminator, TerminatorKind, UnOp,
};
pub use opt::{
    OptStats, compress_goto_chains, fold_constants_and_propagate, optimize_body,
    prune_unreachable_blocks,
};
pub use validate::{MirValidationError, validate, validate_with_types};
