//! Source-backed lowering into owned, edition-neutral function bodies.
mod declarations;
use crate::DefId;
use ae_syntax::Kind;
pub use ae_ty::op::Operator;
pub(crate) use declarations::lower_parsed;
pub use declarations::{lower_package_source, lower_source};

/// Convert a grammar token once, before applying syntax-independent scalar rules.
pub fn lower_operator(token: &Kind) -> Result<Operator, String> {
    Ok(match token {
        Kind::Plus => Operator::Plus,
        Kind::Minus => Operator::Minus,
        Kind::Star => Operator::Star,
        Kind::Slash => Operator::Slash,
        Kind::Percent => Operator::Percent,
        Kind::Bang => Operator::Bang,
        Kind::EqEq => Operator::EqEq,
        Kind::NotEq => Operator::NotEq,
        Kind::Less => Operator::Less,
        Kind::LessEq => Operator::LessEq,
        Kind::Greater => Operator::Greater,
        Kind::GreaterEq => Operator::GreaterEq,
        Kind::And => Operator::And,
        Kind::Or => Operator::Or,
        Kind::Amp => Operator::Amp,
        Kind::Pipe => Operator::Pipe,
        Kind::Caret => Operator::Caret,
        Kind::Shl => Operator::Shl,
        Kind::Shr => Operator::Shr,
        _ => return Err(format!("invalid operator {token:?}")),
    })
}
use ae_syntax::expression::{Expression, ExpressionKind as E};
use ae_syntax::statement::{ElseBranch, Statement, StatementKind as S};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedEnum {
    pub def: DefId,
    pub name: String,
    pub type_params: Vec<String>,
    /// Declaration order defines the discriminants.
    pub variants: Vec<Variant>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    pub payload: Vec<String>,
    pub span: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arm {
    pub pattern: Pattern,
    pub body: Vec<Stmt>,
    pub span: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternKind {
    Wildcard,
    Binding(String),
    Variant {
        owner: String,
        name: String,
        name_span: Range<usize>,
        payload: Option<Vec<Pattern>>,
    },
}

impl From<&ae_syntax::pattern::Pattern> for Pattern {
    fn from(p: &ae_syntax::pattern::Pattern) -> Self {
        use ae_syntax::pattern::PatternKind as P;
        let kind = match &p.kind {
            P::Wildcard => PatternKind::Wildcard,
            P::Binding(n) => PatternKind::Binding(n.clone()),
            P::Variant {
                enum_name,
                variant,
                variant_range,
                payload,
            } => PatternKind::Variant {
                owner: enum_name.clone(),
                name: variant.clone(),
                name_span: variant_range.clone(),
                payload: payload
                    .as_ref()
                    .map(|items| items.iter().map(Self::from).collect()),
            },
        };
        Self {
            kind,
            span: p.range.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedStruct {
    pub def: DefId,
    pub name: String,
    pub type_params: Vec<String>,
    pub fields: Vec<(String, String)>,
    pub copy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedFunction {
    /// Inherent methods and associated functions are scoped by nominal type.
    pub owner: Option<DefId>,
    pub trait_method: bool,
    pub bounds: Vec<(String, String)>,
    pub def: DefId,
    pub name: String,
    pub span: Range<usize>,
    pub type_params: Vec<String>,
    pub params: Vec<(String, String, bool)>,
    pub result: String,
    pub body: Vec<Stmt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stmt {
    Bind(String, bool, Option<String>, Expr),
    Assign(Expr, Option<Operator>, Expr),
    Scope(Vec<Stmt>, Range<usize>),
    Defer(Vec<Stmt>, Range<usize>),
    Effect(Expr),
    Propagate(Option<(String, bool, Option<String>)>, Expr),
    Loop(Vec<Stmt>, Range<usize>),
    Break,
    Continue,
    Return(Expr),
    Assert(Expr),
    Print(Expr),
    Match(Expr, Vec<Arm>, Range<usize>),
    If(Expr, Vec<Stmt>, Vec<Stmt>, Range<usize>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expr {
    pub span: Range<usize>,
    pub kind: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Int(i64),
    FloatBits(u64),
    Bool(bool),
    Char(char),
    Text(String),
    Unit,
    Name(String),
    Unary(Operator, Box<Expr>),
    Cast(Box<Expr>, String),
    Binary(Operator, Box<Expr>, Box<Expr>),
    Specialize(String, Vec<String>),
    Struct(Box<Expr>, Vec<(String, Expr)>),
    Field(Box<Expr>, String),
    Qualified(String, String),
    Borrow(bool, Box<Expr>),
    Array(Vec<Expr>),
    Vector(Vec<Expr>),
    IterationLength(Box<Expr>),
    Index(Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
}

fn expr(src: &str, e: &Expression) -> Result<Expr, String> {
    use Kind as K;
    let kind = match &e.kind {
        E::Atom(K::Number(n)) => Value::Int(*n),
        E::Atom(K::Float(n)) => Value::FloatBits(n.to_bits()),
        E::Atom(K::Text(t)) => Value::Text(t.clone()),
        E::Atom(K::Char(c)) => Value::Char(*c),
        E::Atom(K::True) => Value::Bool(true),
        E::Atom(K::False) => Value::Bool(false),
        E::Atom(K::Ident(n)) => Value::Name(n.clone()),
        E::Unit => Value::Unit,
        E::Group(inner) => expr(src, inner)?.kind,
        E::Prefix { operator, operand } => {
            Value::Unary(lower_operator(operator)?, Box::new(expr(src, operand)?))
        }
        E::Binary {
            operator,
            left,
            right,
        } => Value::Binary(
            lower_operator(operator)?,
            Box::new(expr(src, left)?),
            Box::new(expr(src, right)?),
        ),
        E::Specialization { base, arguments } | E::BracketedCallTarget { base, arguments } => {
            let E::Atom(K::Ident(name)) = &base.kind else {
                return Err("expected named generic function".into());
            };
            Value::Specialize(
                name.clone(),
                arguments
                    .iter()
                    .map(|r| src[r.clone()].trim().to_owned())
                    .collect(),
            )
        }
        E::Struct { target, fields } => Value::Struct(
            Box::new(expr(src, target)?),
            fields
                .iter()
                .map(|field| Ok((field.name.clone(), expr(src, &field.value)?)))
                .collect::<Result<_, String>>()?,
        ),
        E::ScalarCast { base, target } => {
            Value::Cast(Box::new(expr(src, base)?), src[target.clone()].to_owned())
        }
        E::Vector(items) => Value::Vector(
            items
                .iter()
                .map(|item| expr(src, item))
                .collect::<Result<_, _>>()?,
        ),
        E::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| expr(src, item))
                .collect::<Result<_, _>>()?,
        ),
        E::Index { base, index } => {
            Value::Index(Box::new(expr(src, base)?), Box::new(expr(src, index)?))
        }
        E::BorrowArgument {
            mutable,
            name,
            name_range,
            fields,
            index: None,
        } => {
            let mut place = Expr {
                span: name_range.clone(),
                kind: Value::Name(name.clone()),
            };
            for (field, range) in fields {
                place = Expr {
                    span: name_range.start..range.end,
                    kind: Value::Field(Box::new(place), field.clone()),
                };
            }
            Value::Borrow(*mutable, Box::new(place))
        }
        E::Qualified { base, name } => {
            if !matches!(base.kind, E::Atom(K::Ident(_)) | E::Specialization { .. }) {
                return Err("expected type name before ::".into());
            }
            Value::Qualified(src[base.range.clone()].to_owned(), name.clone())
        }
        E::Field { base, name } => Value::Field(Box::new(expr(src, base)?), name.clone()),
        E::Call { callee, arguments } => Value::Call(
            Box::new(expr(src, callee)?),
            arguments
                .iter()
                .map(|e| expr(src, e))
                .collect::<Result<_, _>>()?,
        ),
        _ => {
            return Err(format!(
                "unsupported HIR expression at byte {}",
                e.range.start
            ));
        }
    };
    Ok(Expr {
        span: e.range.clone(),
        kind,
    })
}

fn block(src: &str, body: &[Statement]) -> Result<Vec<Stmt>, String> {
    body.iter()
        .map(|stmt| {
            Ok(match &stmt.kind {
                S::Binding {
                    name,
                    mutable,
                    ty,
                    initializer,
                    ..
                } => {
                    let annotation = ty.clone().map(|r| src[r].to_owned());
                    if let E::Propagate(inner) = &initializer.kind {
                        Stmt::Propagate(
                            Some((name.clone(), *mutable, annotation)),
                            expr(src, inner)?,
                        )
                    } else {
                        Stmt::Bind(name.clone(), *mutable, annotation, expr(src, initializer)?)
                    }
                }
                S::Assign {
                    target,
                    operator,
                    value,
                } => {
                    let op = match operator {
                        Kind::Equal => None,
                        Kind::PlusEqual => Some(Operator::Plus),
                        Kind::MinusEqual => Some(Operator::Minus),
                        Kind::StarEqual => Some(Operator::Star),
                        Kind::SlashEqual => Some(Operator::Slash),
                        Kind::PercentEqual => Some(Operator::Percent),
                        _ => return Err("unsupported assignment operator".into()),
                    };
                    Stmt::Assign(expr(src, target)?, op, expr(src, value)?)
                }
                S::Defer(body) => Stmt::Defer(block(src, body)?, stmt.range.clone()),
                S::Expr {
                    value,
                    propagates: false,
                } => Stmt::Effect(expr(src, value)?),
                S::Expr {
                    value,
                    propagates: true,
                } => {
                    let E::Propagate(inner) = &value.kind else {
                        return Err("missing propagation operand".into());
                    };
                    Stmt::Propagate(None, expr(src, inner)?)
                }
                S::Break => Stmt::Break,
                S::Continue => Stmt::Continue,
                S::ForRange {
                    binding,
                    binding_range,
                    body,
                    ..
                }
                | S::ForIn {
                    binding,
                    binding_range,
                    body,
                    ..
                } => {
                    // Hidden locals cannot collide with source identifiers. Both
                    // bounds and the iterable are evaluated once, before the loop.
                    let cursor = format!("\0cursor{}", stmt.range.start);
                    let limit = format!("\0limit{}", stmt.range.start);
                    let at = |kind| Expr {
                        span: binding_range.clone(),
                        kind,
                    };
                    let current = at(Value::Name(cursor.clone()));
                    let mut setup = Vec::new();
                    let (start, end, item) = match &stmt.kind {
                        S::ForRange { start, end, .. } => {
                            (expr(src, start)?, expr(src, end)?, current.clone())
                        }
                        S::ForIn { iterable, .. } => {
                            let source = format!("\0source{}", stmt.range.start);
                            let value = expr(src, iterable)?;
                            let borrow = at(Value::Borrow(false, Box::new(value)));
                            setup.push(Stmt::Bind(source.clone(), false, None, borrow));
                            let base = at(Value::Name(source));
                            let length = at(Value::IterationLength(Box::new(base.clone())));
                            let item = at(Value::Index(Box::new(base), Box::new(current.clone())));
                            (at(Value::Int(0)), length, item)
                        }
                        _ => unreachable!(),
                    };
                    let done = at(Value::Binary(
                        Operator::GreaterEq,
                        Box::new(current.clone()),
                        Box::new(at(Value::Name(limit.clone()))),
                    ));
                    // Advance before the user body so continue cannot skip it.
                    let mut iteration = vec![
                        Stmt::If(done, vec![Stmt::Break], vec![], binding_range.clone()),
                        Stmt::Bind(binding.clone(), false, None, item),
                        Stmt::Assign(current, Some(Operator::Plus), at(Value::Int(1))),
                    ];
                    iteration.extend(block(src, body)?);
                    setup.push(Stmt::Bind(cursor, true, Some("i64".into()), start));
                    setup.push(Stmt::Bind(limit, false, Some("i64".into()), end));
                    setup.push(Stmt::Loop(iteration, stmt.range.clone()));
                    Stmt::Scope(setup, stmt.range.clone())
                }
                S::While { condition, body } => {
                    // Put the condition inside the loop so continue re-evaluates it.
                    let stop = Expr {
                        span: condition.range.clone(),
                        kind: Value::Unary(Operator::Bang, Box::new(expr(src, condition)?)),
                    };
                    let mut stmts = vec![Stmt::If(
                        stop,
                        vec![Stmt::Break],
                        vec![],
                        condition.range.clone(),
                    )];
                    stmts.extend(block(src, body)?);
                    Stmt::Loop(stmts, stmt.range.clone())
                }
                S::Return(e) => Stmt::Return(expr(src, e)?),
                S::Print(e) => Stmt::Print(expr(src, e)?),
                S::Assert(e) => Stmt::Assert(expr(src, e)?),
                S::Match { subject, arms } => Stmt::Match(
                    expr(src, subject)?,
                    arms.iter()
                        .map(|arm| {
                            Ok(Arm {
                                pattern: Pattern::from(&arm.pattern),
                                body: block(src, &arm.body)?,
                                span: arm.range.clone(),
                            })
                        })
                        .collect::<Result<_, String>>()?,
                    stmt.range.clone(),
                ),
                S::If {
                    condition,
                    then_body,
                    else_body,
                } => {
                    let other = match else_body {
                        None => vec![],
                        Some(ElseBranch::Block(b)) => block(src, b)?,
                        Some(ElseBranch::If(s)) => block(src, std::slice::from_ref(s.as_ref()))?,
                    };
                    Stmt::If(
                        expr(src, condition)?,
                        block(src, then_body)?,
                        other,
                        stmt.range.clone(),
                    )
                }
                _ => {
                    return Err(format!(
                        "unsupported HIR statement at byte {}",
                        stmt.range.start
                    ));
                }
            })
        })
        .collect()
}
