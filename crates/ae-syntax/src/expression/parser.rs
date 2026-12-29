//! Expression entry points, borrow-argument parsing, and Pratt/postfix parser.

use std::ops::Range;

use ae_span::Diagnostic;

use crate::literal::parse_literal;
use crate::operator::{parse_infix_tail, prefix_binding_power};
use crate::{diagnostic_range, Kind, Token};

use super::ast::{ClosureParam, Expression, ExpressionKind, FieldInitializer};

/// Parse operator expressions with calls, indexing, and field access.
/// Collection initializers retain their element syntax. The compiler checks
/// name resolution, array placement, and element types.
pub fn parse_operator_expression(file: &str, source: &str) -> Result<Expression, Diagnostic> {
    let tokens = crate::lex_diagnostic(source).map_err(|mut diagnostic| {
        if let Some(label) = &mut diagnostic.primary {
            label.span.file = Some(file.to_owned());
        }
        diagnostic
    })?;
    let (expression, end) = parse_expression_tokens(file, source, &tokens, 0, true)?;
    let token = &tokens[end];
    if token.kind != Kind::Eof {
        return Err(diagnostic_range(file, source, token.offset..token.end, "expected end of expression"));
    }
    Ok(expression)
}

/// Read one expression from an EOF-terminated lexer stream, returning the
/// first unconsumed token. Statement callers can opt into a final '?'.
pub fn parse_expression_tokens(
    file: &str,
    source: &str,
    tokens: &[Token],
    start: usize,
    allow_propagation: bool,
) -> Result<(Expression, usize), Diagnostic> {
    parse_expression_with(file, source, tokens, start, allow_propagation, false)
}

/// Like [`parse_expression_tokens`], but a trailing `{` never opens a struct
/// literal. Statement callers use this for a condition or an iterable: the
/// brace there belongs to the block that follows (`if flag { ... }`), and the
/// compiler resolves the same way. Rust calls this the "no struct literal in a
/// condition" restriction; without it `if a { .. }` parses as `a { .. }`.
pub fn parse_expression_tokens_no_struct(
    file: &str,
    source: &str,
    tokens: &[Token],
    start: usize,
    allow_propagation: bool,
) -> Result<(Expression, usize), Diagnostic> {
    parse_expression_with(file, source, tokens, start, allow_propagation, true)
}

fn parse_expression_with(
    file: &str,
    source: &str,
    tokens: &[Token],
    start: usize,
    allow_propagation: bool,
    no_struct: bool,
) -> Result<(Expression, usize), Diagnostic> {
    let mut parser = Parser { file, source, tokens, cursor: start, nodes: 0, no_struct };
    let mut expression = parser.expression(0)?;
    if allow_propagation && parser.current().kind == Kind::Question {
        let range = expression.range.start..parser.current().end;
        parser.cursor += 1;
        expression = Expression { kind: ExpressionKind::Propagate(Box::new(expression)), range };
    }
    Ok((expression, parser.cursor))
}

/// Parse a borrowed call argument at an existing token cursor.
pub fn parse_borrow_argument(
    file: &str,
    source: &str,
    tokens: &[Token],
    start: usize,
    required_mutability: Option<bool>,
) -> Result<(Expression, usize), Diagnostic> {
    let error = |token: &Token, message: &str| {
        diagnostic_range(file, source, token.offset..token.end, message)
    };
    let amp = &tokens[start];
    if amp.kind != Kind::Amp {
        return Err(error(amp, &format!("expected Amp, found {:?}", amp.kind)).with_code("E0010"));
    }
    let marker = &tokens[start + 1];
    let mutable = marker.kind == Kind::Mut && required_mutability != Some(false);
    if required_mutability == Some(true) && !mutable {
        return Err(error(marker, "this parameter borrows mutably; write the argument as '&mut name'"));
    }
    let index = start + 1 + usize::from(mutable);
    let token = &tokens[index];
    let Kind::Ident(name) = &token.kind else {
        return Err(error(token, "expected identifier").with_code("E0010"));
    };
    // `&name.field.field` and `&name[expr]` (and `&name.field[expr]`): a
    // borrow of one place inside a binding. Field names are kept with their
    // spans; the bracket's contents are a byte range the compiler parses and
    // type-checks.
    let mut end = index + 1;
    let mut fields: Vec<(String, Range<usize>)> = Vec::new();
    while tokens.get(end).is_some_and(|token| token.kind == Kind::Dot) {
        let dot = &tokens[end];
        let Some(field_token) = tokens.get(end + 1) else {
            return Err(error(dot, "expected a field name after '.'").with_code("E0010"));
        };
        let Kind::Ident(field) = &field_token.kind else {
            return Err(error(field_token, "expected a field name").with_code("E0010"));
        };
        fields.push((field.clone(), field_token.offset..field_token.end));
        end += 2;
    }
    let mut element_index = None;
    if tokens.get(end).is_some_and(|token| token.kind == Kind::LBracket) {
        let open = end;
        let mut depth = 0usize;
        let mut close = None;
        for (offset, token) in tokens[open..].iter().enumerate() {
            match token.kind {
                Kind::LBracket => depth += 1,
                Kind::RBracket => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(open + offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            return Err(error(&tokens[open], "unterminated index in a borrow argument").with_code("E0010"));
        };
        let contents = &tokens[open + 1..close];
        let Some(first) = contents.first() else {
            return Err(error(&tokens[open], "expected an index expression").with_code("E0010"));
        };
        element_index = Some(first.offset..contents[contents.len() - 1].end);
        end = close + 1;
    }
    let kind = ExpressionKind::BorrowArgument {
        mutable,
        name: name.clone(),
        name_range: token.offset..token.end,
        fields,
        index: element_index,
    };
    Ok((Expression { kind, range: amp.offset..tokens[end - 1].end }, end))
}

/// Split a borrow argument's bracket contents at a top-level `..` (ADR-0236's
/// sub-slicing form, `&v[start..end]`). The returned byte ranges are the two
/// bounds; an open side comes back empty so the compiler can name the missing
/// bound. A `..` inside nested brackets or parentheses belongs to an inner
/// expression and is ignored; `None` means the contents are one index.
pub fn split_range_argument(tokens: &[Token], range: &Range<usize>) -> Option<(Range<usize>, Range<usize>)> {
    let start = tokens.partition_point(|token| token.offset < range.start);
    let end = tokens.partition_point(|token| token.end <= range.end);
    let contents = tokens.get(start..end)?;
    let first = contents.first()?;
    let last = contents.last()?;
    let mut depth = 0i32;
    for token in contents {
        match token.kind {
            Kind::LParen | Kind::LBracket | Kind::LBrace => depth += 1,
            Kind::RParen | Kind::RBracket | Kind::RBrace => depth -= 1,
            Kind::DotDot if depth == 0 => {
                return Some((first.offset..token.offset, token.end..last.end));
            }
            _ => {}
        }
    }
    None
}

struct Parser<'a> {
    file: &'a str,
    source: &'a str,
    tokens: &'a [Token],
    cursor: usize,
    nodes: usize,
    /// True inside a statement's condition or iterable position: a `{` there
    /// opens the statement body, never a struct literal.
    no_struct: bool,
}

impl Parser<'_> {
    fn current(&self) -> &Token {
        &self.tokens[self.cursor]
    }

    fn error(&self, message: &str) -> Diagnostic {
        let token = self.current();
        diagnostic_range(self.file, self.source, token.offset..token.end, message)
    }

    fn error_at(&self, index: usize, message: &str) -> Diagnostic {
        let token = &self.tokens[index];
        diagnostic_range(self.file, self.source, token.offset..token.end, message)
    }

    fn count_node(&mut self) -> Result<(), Diagnostic> {
        if self.nodes == 128 {
            return Err(self.error("expression complexity limit exceeded (128)"));
        }
        self.nodes += 1;
        Ok(())
    }

    fn primary_expression(&mut self, no_struct: bool) -> Result<Expression, Diagnostic> {
        let token = &self.tokens[self.cursor];
        let mut range = token.offset..token.end;
        let kind = if let Some(power) = prefix_binding_power(&token.kind) {
            self.cursor += 1;
            // A prefix operator does not end the condition: `!flag {` and
            // `-x < limit {` still have the body's `{` next.
            self.no_struct = no_struct;
            let operand = self.expression(power)?;
            range.end = operand.range.end;
            ExpressionKind::Prefix { operator: token.kind.clone(), operand: Box::new(operand) }
        } else {
            match &token.kind {
                Kind::LParen => {
                    self.cursor += 1;
                    if self.current().kind == Kind::RParen {
                        range.end = self.current().end;
                        self.cursor += 1;
                        ExpressionKind::Unit
                    } else {
                        let inner = self.expression(0)?;
                        crate::expect_token(self.file, self.source, self.current(), Kind::RParen)?;
                        range.end = self.current().end;
                        self.cursor += 1;
                        ExpressionKind::Group(Box::new(inner))
                    }
                }
                _ => return self.atom_or_literal(),
            }
        };
        Ok(Expression { kind, range })
    }

    fn atom_or_literal(&mut self) -> Result<Expression, Diagnostic> {
        let token = &self.tokens[self.cursor];
        let mut range = token.offset..token.end;
        let kind = match &token.kind {
            Kind::Amp => {
                let (argument, end) = parse_borrow_argument(
                    self.file, self.source, self.tokens, self.cursor, None,
                )?;
                self.cursor = end;
                let ExpressionKind::BorrowArgument { name, name_range, mutable, fields, index } = argument.kind else {
                    unreachable!("expected a borrowed binding");
                };
                if index.is_some() || !fields.is_empty() {
                    return Err(self.error("an address cast must borrow a whole binding; '&name.field'/'&name[index]' are call arguments only"));
                }
                if self.current().kind != Kind::As {
                    return Err(self.error("a borrow expression must be cast to a pointer"));
                }
                self.cursor += 1;
                let (target_mutable, pointee) = self.pointer_cast_target()?;
                if mutable != target_mutable {
                    return Err(self.error("pointer qualifier must match the address borrow"));
                }
                range.end = pointee.end;
                ExpressionKind::AddressCast { binding: name, binding_range: name_range, mutable, pointee }
            }
            Kind::LBracket => {
                let elements = self.collection(false)?;
                range.end = self.tokens[self.cursor - 1].end;
                ExpressionKind::Array(elements)
            }
            Kind::Pipe => {
                self.cursor += 1;
                let kind = self.closure(false)?;
                range.end = self.tokens[self.cursor - 1].end;
                kind
            }
            Kind::Or if self.tokens.get(self.cursor + 1).is_some_and(|token| token.kind == Kind::Arrow) => {
                self.cursor += 1;
                let kind = self.closure(true)?;
                range.end = self.tokens[self.cursor - 1].end;
                kind
            }
            Kind::Ident(name) if (name == "vec" || name == "Vec")
                && self.tokens.get(self.cursor + 1).is_some_and(|token| token.kind == Kind::LBracket) =>
            {
                self.cursor += 1;
                let elements = self.collection(true)?;
                range.end = self.tokens[self.cursor - 1].end;
                ExpressionKind::Vector(elements)
            }
            Kind::Ident(_) => {
                self.cursor += 1;
                ExpressionKind::Atom(token.kind.clone())
            }
            _ if parse_literal(token).is_some() => {
                self.cursor += 1;
                ExpressionKind::Atom(token.kind.clone())
            }
            // The typed route's wording and code: these fixtures pin it
            // through `check --json`, and the two parsers must agree.
            _ => return Err(self.error("expected expression").with_code("E0011")),
        };
        Ok(Expression { kind, range })
    }

    fn expression(&mut self, minimum: u8) -> Result<Expression, Diagnostic> {
        self.count_node()?;
        // The restriction is positional: it applies to the top-level operand
        // of a condition, and is lifted inside any bracketed subexpression
        // (`if (Pair { a: 1 }).a == 1`). A binary condition keeps it, because
        // the trailing `{` belongs to the body (`if x > best { .. }`).
        let no_struct = self.no_struct;
        self.no_struct = false;
        let primary = self.primary_expression(no_struct)?;
        let left = self.postfix(primary, no_struct)?;
        // Restore the flag for the binary continuation only: its right operand
        // is still the same condition, so `x > best {` must stop at `{`.
        self.no_struct = no_struct;
        let combined = parse_infix_tail(self, left, minimum, |parser| &parser.current().kind,
            |parser, left, operator, right_power| {
                parser.cursor += 1;
                let right = parser.expression(right_power)?;
                Ok(Expression {
                    range: left.range.start..right.range.end,
                    kind: ExpressionKind::Binary { left: Box::new(left), operator, right: Box::new(right) },
                })
            });
        // The tail's right operands each consumed their own copy of the
        // flag; a sibling operator that follows (`b > 0 && a > x - b {`)
        // still sits in the same condition position, so the entry value —
        // not `false` — is what the caller's continuation must see.
        self.no_struct = no_struct;
        combined
    }

    // The caller consumed the opener (a `|` with parameters, or the `||`
    // shorthand). Parameter types and the return type stay byte ranges —
    // the compiler resolves spellings and capture modes against its scopes.
    fn closure(&mut self, empty_params: bool) -> Result<ExpressionKind, Diagnostic> {
        let mut params = Vec::new();
        if !empty_params {
            loop {
                if params.len() == 16 {
                    return Err(self.error("closure parameter limit exceeded (16)"));
                }
                let token = self.current();
                let name_range = token.offset..token.end;
                let name = crate::parse_identifier(self.file, self.source, token)?.to_owned();
                self.cursor += 1;
                crate::expect_token(self.file, self.source, self.current(), Kind::Colon)?;
                self.cursor += 1;
                let (ty, end) = crate::declaration::type_spelling(
                    self.file, self.source, self.tokens, self.cursor, &[Kind::Comma, Kind::Pipe],
                )?;
                self.cursor = end;
                params.push(ClosureParam { name, name_range, ty });
                if self.current().kind != Kind::Comma {
                    break;
                }
                self.cursor += 1;
            }
            crate::expect_token(self.file, self.source, self.current(), Kind::Pipe)?;
            self.cursor += 1;
        }
        crate::expect_token(self.file, self.source, self.current(), Kind::Arrow)?;
        self.cursor += 1;
        let (return_type, end) = crate::declaration::type_spelling(
            self.file, self.source, self.tokens, self.cursor, &[Kind::LBrace],
        )?;
        self.cursor = end;
        crate::expect_token(self.file, self.source, self.current(), Kind::LBrace)?;
        let body_start = self.cursor;
        let body_end = crate::declaration::brace_body_end(self.tokens, body_start + 1)
            .map_err(|at| self.error_at(at, "expected '}' to close the closure body"))?;
        let body = self.tokens[body_start].offset..self.tokens[body_end - 1].end;
        self.cursor = body_end;
        Ok(ExpressionKind::Closure { params, return_type, body })
    }

    fn collection(&mut self, allow_empty: bool) -> Result<Vec<Expression>, Diagnostic> {
        self.cursor += 1;
        let elements = if self.current().kind == Kind::RBracket {
            if !allow_empty {
                return Err(self.error("array must contain at least one element"));
            }
            Vec::new()
        } else {
            crate::parse_comma_list(self, |parser, _| parser.expression(0), |parser| {
                if parser.current().kind != Kind::Comma {
                    return false;
                }
                parser.cursor += 1;
                true
            })?
        };
        crate::expect_token(self.file, self.source, self.current(), Kind::RBracket)?;
        self.cursor += 1;
        Ok(elements)
    }

    fn index(&mut self, base: Expression) -> Result<ExpressionKind, Diagnostic> {
        let index = self.expression(0)?;
        crate::expect_token(self.file, self.source, self.current(), Kind::RBracket)?;
        self.cursor += 1;
        Ok(ExpressionKind::Index { base: Box::new(base), index: Box::new(index) })
    }

    fn struct_fields(&mut self) -> Result<Vec<FieldInitializer>, Diagnostic> {
        let mut fields = Vec::new();
        while self.current().kind != Kind::RBrace {
            let token = self.current();
            let name = crate::parse_identifier(self.file, self.source, token)?.to_owned();
            let name_range = token.offset..token.end;
            self.cursor += 1;
            if self.current().kind != Kind::Colon {
                return Err(self.error("expected ':' after struct field name"));
            }
            self.cursor += 1;
            let value = self.expression(0)?;
            fields.push(FieldInitializer { name, name_range, value });
            if self.current().kind == Kind::Comma {
                self.cursor += 1;
            }
        }
        self.cursor += 1;
        Ok(fields)
    }

    fn call_argument(&mut self) -> Result<Expression, Diagnostic> {
        if self.current().kind != Kind::Amp {
            return self.expression(0);
        }
        let name_index = self.cursor + 1 + usize::from(self.tokens[self.cursor + 1].kind == Kind::Mut);
        if self.tokens.get(name_index + 1).is_some_and(|token| token.kind == Kind::As) {
            return self.expression(0);
        }
        self.count_node()?;
        let (argument, end) = parse_borrow_argument(self.file, self.source, self.tokens, self.cursor, None)?;
        self.cursor = end;
        Ok(argument)
    }

    fn pointer_cast_target(&mut self) -> Result<(bool, Range<usize>), Diagnostic> {
        if self.current().kind != Kind::Star {
            return Err(self.error("expected '*' after 'as'"));
        }
        self.cursor += 1;
        let mutable = crate::declaration::pointer_mutability(
            self.file, self.source, self.current(),
        )?;
        self.cursor += 1;
        if !matches!(self.current().kind, Kind::Ident(_)) {
            return Err(self.error("expected a pointee type"));
        }
        let start = self.current().offset;
        self.cursor += 1;
        if self.current().kind == Kind::LBracket {
            let (_, end) = crate::declaration::expression_type_arguments(
                self.file, self.source, self.tokens, self.cursor,
            )?;
            self.cursor = end;
        }
        Ok((mutable, start..self.tokens[self.cursor - 1].end))
    }

    fn postfix(&mut self, mut base: Expression, no_struct: bool) -> Result<Expression, Diagnostic> {
        // `[` continues the postfix chain after a name, a field of one, an
        // index of one (`n[i][j]`), or a call result (the deref chains read
        // views through calls — ADR-0245); any other base leaves the bracket
        // for the caller's own diagnostic (`expected RParen, found LBracket`).
        while matches!(self.current().kind, Kind::LParen | Kind::Dot | Kind::ColonColon | Kind::As)
            || (self.current().kind == Kind::LBracket
                && matches!(&base.kind, ExpressionKind::Atom(Kind::Ident(_)) | ExpressionKind::Field { .. } | ExpressionKind::Index { .. } | ExpressionKind::Qualified { .. } | ExpressionKind::Call { .. }))
            || (!no_struct && self.current().kind == Kind::LBrace
                && matches!(base.kind, ExpressionKind::Atom(Kind::Ident(_)) | ExpressionKind::Specialization { .. }))
        {
            self.count_node()?;
            let start = base.range.start;
            let opener = &self.tokens[self.cursor].kind;
            self.cursor += 1;
            let kind = match opener {
                Kind::LParen => {
                    let arguments = if self.current().kind == Kind::RParen {
                        Vec::new()
                    } else {
                        crate::parse_comma_list(self, |parser, _| parser.call_argument(), |parser| {
                            if parser.current().kind != Kind::Comma {
                                return false;
                            }
                            parser.cursor += 1;
                            true
                        })?
                    };
                    crate::expect_token(self.file, self.source, self.current(), Kind::RParen)?;
                    self.cursor += 1;
                    ExpressionKind::Call { callee: Box::new(base), arguments }
                }
                _ => self.non_call_postfix(base, opener)?,
            };
            base = Expression { kind, range: start..self.tokens[self.cursor - 1].end };
        }
        Ok(base)
    }

    fn non_call_postfix(&mut self, base: Expression, opener: &Kind) -> Result<ExpressionKind, Diagnostic> {
        Ok(match opener {
            // `[` after a name or a qualified path: a type-argument list
            // (`Pair[string, i64]`, `ptr::null[T]`), a call with explicit
            // type arguments (`identity[i64](41)`), or an index of a
            // binding; the lookahead decides.
            Kind::LBracket if matches!(&base.kind, ExpressionKind::Atom(Kind::Ident(_)) | ExpressionKind::Qualified { .. }) => {
                let start = self.cursor - 1;
                let end = crate::declaration::skip_type_parameter_list(self.tokens, start);
                if self.tokens.get(end).is_some_and(|token| matches!(token.kind, Kind::ColonColon | Kind::LBrace)) {
                    // `Name[...] ::` / `Name[...] {` is a generic
                    // instantiation (`Pair[string, i64] { ... }`,
                    // `Option[i64]::Some`) — unless the bracket contents
                    // are not a type argument list, in which case this
                    // was an index whose value a brace follows
                    // (`if arr[i + 1] {`). Names are the only authority
                    // here, and the grammar has none, so a non-type
                    // spelling falls back to indexing and the caller
                    // owns the brace (ADR-0228's grammar survey).
                    match crate::declaration::expression_type_arguments(
                        self.file, self.source, self.tokens, start,
                    ) {
                        Ok((arguments, args_end)) => {
                            self.cursor = args_end;
                            ExpressionKind::Specialization { base: Box::new(base), arguments }
                        }
                        _ => self.index(base)?,
                    }
                } else if self.tokens.get(end).is_some_and(|token| token.kind == Kind::LParen) {
                    match crate::declaration::expression_type_arguments(
                        self.file, self.source, self.tokens, start,
                    ) {
                        Ok((arguments, end)) if matches!(self.tokens[start + 1].kind, Kind::Ident(_)) => {
                            self.cursor = end;
                            ExpressionKind::BracketedCallTarget { base: Box::new(base), arguments }
                        }
                        _ => self.index(base)?,
                    }
                } else {
                    self.index(base)?
                }
            }
            Kind::LBracket => self.index(base)?,
            Kind::LBrace => {
                let fields = self.struct_fields()?;
                ExpressionKind::Struct { target: Box::new(base), fields }
            }
            Kind::As => {
                if matches!(self.current().kind, Kind::Ident(_)) {
                    let token = self.current().clone();
                    let end = if matches!(&token.kind, Kind::Ident(name) if name == "dyn")
                        && self.tokens.get(self.cursor + 1).is_some_and(|next| matches!(next.kind, Kind::Ident(_)))
                    {
                        self.cursor += 2;
                        self.tokens[self.cursor - 1].end
                    } else {
                        self.cursor += 1;
                        token.end
                    };
                    ExpressionKind::ScalarCast {
                        base: Box::new(base),
                        target: token.offset..end,
                    }
                } else {
                    let (mutable, pointee) = self.pointer_cast_target()?;
                    ExpressionKind::PointerCast { base: Box::new(base), mutable, pointee }
                }
            }
            Kind::Dot => {
                let name = crate::parse_identifier(self.file, self.source, self.current())?.to_owned();
                self.cursor += 1;
                ExpressionKind::Field { base: Box::new(base), name }
            }
            Kind::ColonColon => {
                let (name, end) = crate::pattern::parse_variant_suffix(
                    self.file, self.source, self.tokens, self.cursor - 1,
                )?;
                self.cursor = end;
                ExpressionKind::Qualified { base: Box::new(base), name }
            }
            _ => unreachable!("postfix opener"),
        })
    }
}
