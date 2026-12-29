//! Compact Typed HIR (THIR) with <= 25 expression variants (AE-重构方案 §4.2 / Phase 3).
//!
//! Replaces the legacy 230-variant `typed_tree::Expr` by keeping only orthogonal
//! core language forms; all OS/network/container operations lower as normal
//! calls (`Call`) or minimal compiler intrinsics (`Intrinsic`).

use ae_span::Span;
use crate::{DefId, IntrinsicId, TyCtx, TyId, TyMut};

/// Local variable slot within a [`ThirBody`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ThirLocal(pub u32);

/// Compact typed expression node (capped at 25 variants).
#[derive(Clone, Debug, PartialEq)]
pub enum ThirExprKind {
    LiteralInt(i128),
    LiteralFloat(f64),
    LiteralBool(bool),
    LiteralChar(char),
    LiteralStr(String),
    Unit,
    Local(ThirLocal),
    Global(DefId),
    Field { base: Box<ThirExpr>, field: u32 },
    Index { base: Box<ThirExpr>, index: Box<ThirExpr> },
    Deref(Box<ThirExpr>),
    Borrow { mutability: TyMut, target: Box<ThirExpr> },
    Unary { op: ThirUnaryOp, operand: Box<ThirExpr> },
    Binary { op: ThirBinaryOp, lhs: Box<ThirExpr>, rhs: Box<ThirExpr> },
    Cast { expr: Box<ThirExpr>, target: TyId },
    Call { callee: Box<ThirExpr>, args: Vec<ThirExpr> },
    Intrinsic { id: IntrinsicId, args: Vec<ThirExpr> },
    Aggregate { def: DefId, variant: Option<u32>, fields: Vec<ThirExpr> },
    Tuple(Vec<ThirExpr>),
    Array(Vec<ThirExpr>),
    Block { stmts: Vec<ThirStmt>, tail: Option<Box<ThirExpr>> },
    If { cond: Box<ThirExpr>, then_branch: Box<ThirExpr>, else_branch: Option<Box<ThirExpr>> },
    Match { scrutinee: Box<ThirExpr>, arms: Vec<ThirArm> },
    Loop(Box<ThirExpr>),
    Closure { def: DefId, captures: Vec<ThirExpr> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThirUnaryOp {
    Len,
    Neg,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThirBinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    And,
    Or,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThirExpr {
    pub ty: TyId,
    pub span: Span,
    pub kind: ThirExprKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ThirStmt {
    Propagate {
        value: ThirExpr,
        success: Option<(ThirLocal, TyId)>,
        error: Option<(ThirLocal, TyId)>,
        failure: ThirExpr,
    },
    Let { local: ThirLocal, init: ThirExpr },
    Assign { place: ThirExpr, op: Option<ThirBinaryOp>, value: ThirExpr },
    Expr(ThirExpr),
    Return(Option<ThirExpr>),
    Break(Option<ThirExpr>),
    Continue,
    Defer(ThirExpr),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThirArm {
    pub pattern: ThirPattern,
    pub body: ThirExpr,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ThirPattern {
    Wildcard,
    Bind(ThirLocal, TyId),
    Variant { tag: usize, fields: Vec<ThirPattern> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThirBody {
    pub def: DefId,
    pub name: String,
    pub params: Vec<(ThirLocal, TyId)>,
    pub ret_ty: TyId,
    pub body: ThirExpr,
}

#[derive(Clone, Debug, Default)]
pub struct ThirProgram {
    pub ty_ctx: TyCtx,
    pub bodies: Vec<ThirBody>,
    pub enums: std::collections::BTreeMap<TyId, Vec<ThirVariant>>,
    pub structs: std::collections::BTreeMap<TyId,ThirStruct>,
    pub runtime_calls: std::collections::BTreeMap<DefId,String>,
}


#[derive(Clone, Debug)]
pub struct ThirVariant {
    pub name: String,
    pub payload: Vec<TyId>,
}

#[derive(Clone, Debug)]
pub struct ThirStruct {
    pub fields: Vec<(String, TyId)>,
    pub copy: bool,
}
