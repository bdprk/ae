//! Source positions recorded on lowered intrinsic bindings.

use super::super::SourceSpan;
use crate::frontend::{Expr, Statement};

// The source position of a builtin expression that materialises a temporary,
// plus the base variable's position for the container readers whose moved
// probe reports the variable occurrence.
pub(super) fn expr_source_span(expr: &Expr) -> SourceSpan {
    let variable = |e: &Expr| match e {
        Expr::Variable(_, _, line, col) => (*line, *col),
        _ => (0, 0),
    };
    match expr {
        Expr::Len(inner, line, col) => {
            let (base_line, base_col) = variable(inner);
            SourceSpan { line: *line, col: *col, base_line, base_col }
        }
        Expr::Bytes(inner, line, col) => {
            let (base_line, base_col) = variable(inner);
            SourceSpan { line: *line, col: *col, base_line, base_col }
        }
        Expr::Slice(base, _, _, line, col) => {
            let (base_line, base_col) = variable(base);
            SourceSpan { line: *line, col: *col, base_line, base_col }
        }
        Expr::Trim(inner, line, col) => {
            let (base_line, base_col) = variable(inner);
            SourceSpan { line: *line, col: *col, base_line, base_col }
        }
        Expr::Find(hay, _, _, line, col)
        | Expr::Split(hay, _, line, col)
        | Expr::Contains(hay, _, line, col) => {
            let (base_line, base_col) = variable(hay);
            SourceSpan { line: *line, col: *col, base_line, base_col }
        }
        Expr::ParseInt(inner, _, line, col) => {
            let (base_line, base_col) = variable(inner);
            SourceSpan { line: *line, col: *col, base_line, base_col }
        }
        Expr::VecIndexOf(_, _, line, col, _) => SourceSpan { line: *line, col: *col, base_line: 0, base_col: 0 },
        Expr::Neg(_, line, col) => SourceSpan { line: *line, col: *col, base_line: 0, base_col: 0 },
        Expr::VecIndex(_, _, line, col, ..) | Expr::StrVecIndex(_, _, line, col, _) => {
            SourceSpan { line: *line, col: *col, base_line: 0, base_col: 0 }
        }
        Expr::ScalarCast(_, _, _, line, col) => SourceSpan { line: *line, col: *col, base_line: 0, base_col: 0 },
        Expr::ToString(_, line, col) | Expr::BoolToString(_, line, col) | Expr::FloatToString(_, line, col) => {
            SourceSpan { line: *line, col: *col, base_line: 0, base_col: 0 }
        }
        _ => SourceSpan::default(),
    }
}


// A statement that lowers an intrinsic binding records the source position
// its emitted probe reports: a string-vector push of an owned string local
// probes the value occurrence.
pub(super) fn statement_source_span(statement: &Statement) -> SourceSpan {
    match statement {
        Statement::StrVecPush(_, Expr::Variable(_, _, line, col), ..) => SourceSpan {
            line: *line,
            col: *col,
            base_line: *line,
            base_col: *col,
        },
        _ => SourceSpan::default(),
    }
}

// The value occurrence of a field store: an owned string local moved into a
// field probes that position before the store.
pub(super) fn field_store_value_span(value: &Expr) -> SourceSpan {
    match value {
        Expr::Variable(_, _, line, col) => SourceSpan {
            line: *line,
            col: *col,
            base_line: *line,
            base_col: *col,
        },
        _ => SourceSpan::default(),
    }
}
