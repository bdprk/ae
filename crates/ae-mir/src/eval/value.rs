//! Public value and error types for the pure MIR reference evaluator.

use std::fmt;

use ae_ty::{DefId, FloatTy, IntTy};

use crate::ir::{AggregateKind, BasicBlockId, LocalId};
use crate::validate::MirValidationError;

/// Default maximum number of execution steps before [`MirEvalError::StepLimitExceeded`].
pub const DEFAULT_STEP_LIMIT: usize = 100_000;

/// Default maximum call stack depth before [`MirEvalError::CallDepthExceeded`].
pub const DEFAULT_CALL_DEPTH_LIMIT: usize = 128;

/// Runtime value produced and consumed by the MIR reference evaluator.
#[derive(Clone, Debug, PartialEq)]
pub enum MirValue {
    Unit,
    Bool(bool),
    Char(char),
    Int(i128, IntTy),
    Float(f64, FloatTy),
    String(String),
    FnDef(DefId),
    Tuple(Vec<MirValue>),
    Array(Vec<MirValue>),
    Aggregate {
        kind: AggregateKind,
        fields: Vec<MirValue>,
    },
    Enum {
        def_id: usize,
        variant: usize,
        fields: Vec<MirValue>,
    },
}

impl MirValue {
    pub fn i8(v: i8) -> Self {
        Self::Int(i128::from(v), IntTy::I8)
    }

    pub fn i32(v: i32) -> Self {
        Self::Int(i128::from(v), IntTy::I32)
    }

    pub fn i64(v: i64) -> Self {
        Self::Int(i128::from(v), IntTy::I64)
    }

    pub fn u8(v: u8) -> Self {
        Self::Int(i128::from(v), IntTy::U8)
    }

    pub fn u32(v: u32) -> Self {
        Self::Int(i128::from(v), IntTy::U32)
    }

    pub fn u64(v: u64) -> Self {
        Self::Int(i128::from(v), IntTy::U64)
    }

    pub fn usize(v: usize) -> Self {
        Self::Int(v as i128, IntTy::Usize)
    }

    pub fn f32(v: f32) -> Self {
        Self::Float(f64::from(v), FloatTy::F32)
    }

    pub fn f64(v: f64) -> Self {
        Self::Float(v, FloatTy::F64)
    }
}

/// Structured runtime/trap errors reported by [`super::eval_body`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MirEvalError {
    InvalidBody(Vec<MirValidationError>),
    ArgCountMismatch { expected: usize, found: usize },
    UninitializedRead { block: BasicBlockId, local: LocalId },
    UseAfterMove { block: BasicBlockId, local: LocalId },
    DivisionByZero { block: BasicBlockId },
    RemainderByZero { block: BasicBlockId },
    IntegerOverflow { block: BasicBlockId, detail: String },
    AssertionFailed { block: BasicBlockId, message: String },
    UnreachableExecuted { block: BasicBlockId },
    StepLimitExceeded { limit: usize },
    CallDepthExceeded { limit: usize },
    UnknownFunction { block: BasicBlockId, name: String },
    IndexOutOfBounds { block: BasicBlockId, index: i128, len: usize },
    InvalidProjection { block: BasicBlockId, detail: String },
    TypeMismatch { block: BasicBlockId, detail: String },
    UnsupportedFeature { block: BasicBlockId, detail: String },
}

impl fmt::Display for MirEvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBody(errs) => write!(f, "invalid MIR body ({} error(s))", errs.len()),
            Self::ArgCountMismatch { expected, found } => {
                write!(f, "argument count mismatch: expected {expected}, found {found}")
            }
            Self::UninitializedRead { block, local } => {
                write!(f, "bb{}: read of uninitialized local _{}", block.0, local.0)
            }
            Self::UseAfterMove { block, local } => {
                write!(f, "bb{}: use after move of local _{}", block.0, local.0)
            }
            Self::DivisionByZero { block } => write!(f, "bb{}: division by zero", block.0),
            Self::RemainderByZero { block } => write!(f, "bb{}: remainder by zero", block.0),
            Self::IntegerOverflow { block, detail } => {
                write!(f, "bb{}: integer overflow: {detail}", block.0)
            }
            Self::AssertionFailed { block, message } => {
                write!(f, "bb{}: assertion failed: {message}", block.0)
            }
            Self::UnreachableExecuted { block } => {
                write!(f, "bb{}: reached Unreachable terminator", block.0)
            }
            Self::StepLimitExceeded { limit } => {
                write!(f, "MIR evaluator exceeded step limit of {limit}")
            }
            Self::CallDepthExceeded { limit } => {
                write!(f, "MIR evaluator exceeded call depth limit of {limit}")
            }
            Self::UnknownFunction { block, name } => {
                write!(f, "bb{}: unknown function `{name}`", block.0)
            }
            Self::IndexOutOfBounds { block, index, len } => {
                write!(f, "bb{}: index {index} out of bounds for length {len}", block.0)
            }
            Self::InvalidProjection { block, detail } => {
                write!(f, "bb{}: invalid projection: {detail}", block.0)
            }
            Self::TypeMismatch { block, detail } => {
                write!(f, "bb{}: type mismatch: {detail}", block.0)
            }
            Self::UnsupportedFeature { block, detail } => {
                write!(f, "bb{}: unsupported MIR feature: {detail}", block.0)
            }
        }
    }
}

impl std::error::Error for MirEvalError {}
