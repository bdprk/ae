//! Public value and error types for the pure MIR reference evaluator.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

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
    /// Shared mutable vector storage. Copies share the same header.
    Vector(Rc<RefCell<Vec<MirValue>>>),
    /// Mutable window over a vector. Writes go through to the owner.
    Slice {
        buf: Rc<RefCell<Vec<MirValue>>>,
        start: usize,
        len: usize,
    },
    /// Shared mutable map storage. Copies share the same header.
    Map(Rc<RefCell<Vec<(MapKey, MirValue)>>>),
    /// A reference to a value cell (`Rvalue::Ref` / `AddressOf`).
    Alias(Rc<RefCell<MirValue>>),
    /// An owned local that has been borrowed; copies peel, refs share the cell.
    Owner(Rc<RefCell<MirValue>>),
    /// Token cursor used by `tokens` / `advance_tokens`.
    Tokens(Rc<RefCell<TokenCursor>>),
    /// Trait object: vtable id plus the moved concrete payload.
    Dyn {
        vtid: usize,
        data: Box<MirValue>,
    },
    /// Heap buffer allocated by `ae_std_alloc`. `index` is the element offset.
    Ptr {
        buf: Rc<RefCell<Vec<MirValue>>>,
        index: usize,
    },
}

impl MirValue {
    /// Builds a pointer to element `index` of `buf`.
    pub fn ptr(buf: Rc<RefCell<Vec<MirValue>>>, index: usize) -> Self {
        Self::Ptr { buf, index }
    }

    /// Reads the pointed-to element, if this value is a live pointer.
    pub fn ptr_get(&self) -> Option<MirValue> {
        match self {
            Self::Ptr { buf, index } => buf.borrow().get(*index).cloned(),
            Self::Alias(cell) | Self::Owner(cell) => cell.borrow().ptr_get(),
            _ => None,
        }
    }
}

/// Shared token cursor state.
#[derive(Clone, Debug, PartialEq)]
pub struct TokenCursor {
    pub text: String,
    pub sep: String,
    pub pos: usize,
    pub done: bool,
    pub current: String,
}

/// Hashable map key used by the MIR evaluator.
#[derive(Clone, Debug, PartialEq)]
pub enum MapKey {
    Str(String),
    Int(i128),
}

impl MapKey {
    pub fn from_value(value: &MirValue) -> Option<Self> {
        match value {
            MirValue::String(s) => Some(Self::Str(s.clone())),
            MirValue::Int(v, _) => Some(Self::Int(*v)),
            MirValue::Alias(cell) | MirValue::Owner(cell) => Self::from_value(&cell.borrow()),
            _ => None,
        }
    }

    pub fn to_value(&self, as_string: bool) -> MirValue {
        match self {
            Self::Str(s) => MirValue::String(s.clone()),
            Self::Int(v) if as_string => MirValue::String(v.to_string()),
            Self::Int(v) => MirValue::Int(*v, IntTy::I64),
        }
    }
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

    pub fn vector(elems: Vec<MirValue>) -> Self {
        Self::Vector(Rc::new(RefCell::new(elems)))
    }

    /// Builds a slice covering `len` elements of `buf` starting at `start`.
    pub fn slice(buf: Rc<RefCell<Vec<MirValue>>>, start: usize, len: usize) -> Self {
        Self::Slice { buf, start, len }
    }

    pub fn map(entries: Vec<(MapKey, MirValue)>) -> Self {
        Self::Map(Rc::new(RefCell::new(entries)))
    }

    /// Copies a value for `Operand::Copy`. Token cursors get a private
    /// snapshot so nested `for` loops do not share one cursor.
    pub fn copied(&self) -> Self {
        match self.peel() {
            Self::Tokens(cursor) => {
                Self::Tokens(Rc::new(RefCell::new(cursor.borrow().clone())))
            }
            other => other,
        }
    }

    /// Borrows a container element as a view when the element owns resources.
    pub fn borrow_view(slot: &mut MirValue) -> MirValue {
        match slot {
            Self::Alias(cell) | Self::Owner(cell) => Self::Alias(cell.clone()),
            Self::Int(_, _)
            | Self::Bool(_)
            | Self::Float(_, _)
            | Self::Char(_)
            | Self::Unit
            | Self::FnDef(_) => slot.clone(),
            other => {
                let cell = Rc::new(RefCell::new(other.clone()));
                *other = Self::Owner(cell.clone());
                Self::Alias(cell)
            }
        }
    }

    /// Follows alias cells to the stored value.
    pub fn peel(&self) -> MirValue {
        match self {
            Self::Alias(cell) | Self::Owner(cell) => cell.borrow().peel(),
            other => other.clone(),
        }
    }

    /// Moves out of alias/owner cells without cloning shared container headers.
    pub fn into_peel(self) -> MirValue {
        match self {
            Self::Alias(cell) | Self::Owner(cell) => cell.borrow().clone().into_peel(),
            other => other,
        }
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
    Trap { block: BasicBlockId, message: String },
    InvalidProjection { block: BasicBlockId, detail: String },
    TypeMismatch { block: BasicBlockId, detail: String },
    UnsupportedFeature { block: BasicBlockId, detail: String },
    ProgramExit { code: u8 },
    Spanned {
        line: usize,
        column: usize,
        source: Box<MirEvalError>,
    },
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
                if message.starts_with("ae:") {
                    write!(f, "{message}")
                } else {
                    write!(f, "bb{}: assertion failed: {message}", block.0)
                }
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
            Self::Trap { block, message } => write!(f, "bb{}: {message}", block.0),
            Self::InvalidProjection { block, detail } => {
                write!(f, "bb{}: invalid projection: {detail}", block.0)
            }
            Self::TypeMismatch { block, detail } => {
                write!(f, "bb{}: type mismatch: {detail}", block.0)
            }
            Self::UnsupportedFeature { block, detail } => {
                write!(f, "bb{}: unsupported MIR feature: {detail}", block.0)
            }
            Self::ProgramExit { code } => write!(f, "program exited with code {code}"),
            Self::Spanned {
                line,
                column,
                source,
            } => write!(f, "ae:{line}:{column}: {}", source.user_message()),
        }
    }
}

impl MirEvalError {
    pub fn user_message(&self) -> String {
        match self {
            Self::DivisionByZero { .. } => "division by zero".to_string(),
            Self::RemainderByZero { .. } => "division by zero".to_string(),
            Self::IndexOutOfBounds { .. } => "array index out of bounds".to_string(),
            Self::Trap { message, .. } => message.clone(),
            Self::AssertionFailed { message, .. } => message
                .strip_prefix("assertion failed: ")
                .unwrap_or(message)
                .to_string(),
            Self::Spanned { source, .. } => source.user_message(),
            other => other.to_string(),
        }
    }

    pub(super) fn at_operation(self, line: usize, column: usize) -> Self {
        if matches!(self, Self::Spanned { .. }) || self.block_id().is_none()
            || matches!(&self, Self::AssertionFailed { message, .. } if message.starts_with("ae:"))
        {
            return self;
        }
        Self::Spanned { line, column, source: Box::new(self) }
    }

    pub fn with_body_span(self, body: &crate::ir::Body) -> Self {
        if matches!(self, Self::ProgramExit { .. } | Self::Spanned { .. }) {
            return self;
        }
        if let Self::AssertionFailed { message, .. } = &self
            && message.starts_with("ae:")
        {
            return self;
        }
        let Some(block) = self.block_id() else {
            return self;
        };
        let span = body
            .basic_blocks
            .get(block.index())
            .and_then(|bb| {
                bb.terminator
                    .as_ref()
                    .and_then(|term| term.span.clone())
                    .or_else(|| bb.statements.iter().rev().find_map(|stmt| stmt.span.clone()))
            })
            .or_else(|| body.span.clone());
        match span {
            Some(span) => Self::Spanned {
                line: span.line,
                column: span.column,
                source: Box::new(self),
            },
            None => self,
        }
    }

    fn block_id(&self) -> Option<crate::ir::BasicBlockId> {
        match self {
            Self::UninitializedRead { block, .. }
            | Self::UseAfterMove { block, .. }
            | Self::DivisionByZero { block }
            | Self::RemainderByZero { block }
            | Self::IntegerOverflow { block, .. }
            | Self::AssertionFailed { block, .. }
            | Self::UnreachableExecuted { block }
            | Self::UnknownFunction { block, .. }
            | Self::IndexOutOfBounds { block, .. }
            | Self::Trap { block, .. }
            | Self::InvalidProjection { block, .. }
            | Self::TypeMismatch { block, .. }
            | Self::UnsupportedFeature { block, .. } => Some(*block),
            Self::Spanned { source, .. } => source.block_id(),
            _ => None,
        }
    }
}

impl std::error::Error for MirEvalError {}
