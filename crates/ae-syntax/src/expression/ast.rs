//! Expression AST node definitions.

use std::ops::Range;

use crate::Kind;

#[derive(Clone, Debug, PartialEq)]
pub struct Expression {
    pub kind: ExpressionKind,
    pub range: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldInitializer {
    pub name: String,
    pub name_range: Range<usize>,
    pub value: Expression,
}

/// One `name: Type` in a closure's parameter list. The type stays a byte
/// range: the shared parser records the spelling, the compiler resolves it.
#[derive(Clone, Debug, PartialEq)]
pub struct ClosureParam {
    pub name: String,
    pub name_range: Range<usize>,
    pub ty: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExpressionKind {
    Atom(Kind),
    Unit,
    Group(Box<Expression>),
    Propagate(Box<Expression>),
    AddressCast { binding: String, binding_range: Range<usize>, mutable: bool, pointee: Range<usize> },
    PointerCast { base: Box<Expression>, mutable: bool, pointee: Range<usize> },
    /// `base as TypeName` for a scalar spelling (`i64`, `f64`, ...). The
    /// compiler owns the cast semantics; the grammar keeps the target range.
    ScalarCast { base: Box<Expression>, target: Range<usize> },
    BorrowArgument { mutable: bool, name: String, name_range: Range<usize>, fields: Vec<(String, Range<usize>)>, index: Option<Range<usize>> },
    Array(Vec<Expression>),
    Vector(Vec<Expression>),
    Struct { target: Box<Expression>, fields: Vec<FieldInitializer> },
    Call { callee: Box<Expression>, arguments: Vec<Expression> },
    Index { base: Box<Expression>, index: Box<Expression> },
    Field { base: Box<Expression>, name: String },
    Specialization { base: Box<Expression>, arguments: Vec<Range<usize>> },
    // A name followed by brackets and a call can denote specialization or
    // indexing. The resolver can use these ranges once the name is known.
    BracketedCallTarget { base: Box<Expression>, arguments: Vec<Range<usize>> },
    Qualified { base: Box<Expression>, name: String },
    /// `|name: Type, ...| -> Ret { ... }` / `|| -> Ret { ... }`. The body is
    /// an opaque brace-balanced range: statement parsing stays with the
    /// caller, capture inference with the compiler.
    Closure { params: Vec<ClosureParam>, return_type: Range<usize>, body: Range<usize> },
    Prefix { operator: Kind, operand: Box<Expression> },
    Binary { left: Box<Expression>, operator: Kind, right: Box<Expression> },
}
