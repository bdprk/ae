//! Expression AST types, entry points, and Pratt/postfix expression parser.

mod ast;
mod parser;
#[cfg(test)]
mod tests;

pub use ast::{ClosureParam, Expression, ExpressionKind, FieldInitializer};
pub use parser::{
    parse_borrow_argument, parse_expression_tokens, parse_expression_tokens_no_struct,
    parse_operator_expression, split_range_argument,
};
