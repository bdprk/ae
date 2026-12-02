use std::ops::Range;

use crate::{Diagnostic, Kind, Token};

use super::parser::DeclarationParser;

/// Find the token immediately after the brace body whose opening brace has
/// already been consumed. On failure, return the position of the end token.
pub fn brace_body_end(tokens: &[Token], start: usize) -> Result<usize, usize> {
    delimited_body_end(tokens, start, Kind::LBrace, Kind::RBrace)
}

/// Capture a type spelling as a byte range, stopping before any of `stops`
/// (bracket-nested tokens never stop the scan). Closure headers use this for
/// parameter and return types; the spelling is re-resolved by the compiler,
/// which owns the semantic type rules.
pub fn type_spelling(
    file: &str,
    source: &str,
    tokens: &[Token],
    start: usize,
    stops: &[Kind],
) -> Result<(Range<usize>, usize), Diagnostic> {
    let mut parser = DeclarationParser {
        file,
        source,
        tokens,
        pos: start,
    };
    let ty = parser.ty(stops, false)?;
    Ok((ty, parser.pos))
}

/// Skip a generic parameter list if it starts at this token. An incomplete
/// list stops at EOF so the caller can handle it in its normal error path.
pub fn skip_type_parameter_list(tokens: &[Token], start: usize) -> usize {
    if !tokens
        .get(start)
        .is_some_and(|token| token.kind == Kind::LBracket)
    {
        return start;
    }
    delimited_body_end(tokens, start + 1, Kind::LBracket, Kind::RBracket)
        .unwrap_or_else(|end| end)
}

fn delimited_body_end(
    tokens: &[Token],
    start: usize,
    open: Kind,
    close: Kind,
) -> Result<usize, usize> {
    let mut depth = 1;
    for (index, token) in tokens.iter().enumerate().skip(start) {
        match token.kind {
            ref kind if *kind == open => depth += 1,
            ref kind if *kind == close => {
                depth -= 1;
                if depth == 0 {
                    return Ok(index + 1);
                }
            }
            Kind::Eof => return Err(index),
            _ => {}
        }
    }
    Err(tokens.len())
}

/// Locate the next top-level trait for forward registration. A malformed
/// trailing body is left for the declaration parser to diagnose.
pub fn next_top_level_trait(tokens: &[Token], mut cursor: usize) -> Option<usize> {
    while let Some(token) = tokens.get(cursor) {
        match token.kind {
            Kind::Trait => return Some(cursor),
            Kind::LBrace => cursor = brace_body_end(tokens, cursor + 1).ok()?,
            Kind::Eof => break,
            _ => cursor += 1,
        }
    }
    None
}

/// Read the qualifier after the star in a raw pointer type.
pub fn pointer_mutability(file: &str, source: &str, token: &Token) -> Result<bool, Diagnostic> {
    match token.kind {
        Kind::Mut => Ok(true),
        Kind::Const => Ok(false),
        _ => Err(crate::diagnostic_range(
            file,
            source,
            token.offset..token.end,
            "expected 'const' or 'mut' after '*' in a pointer type",
        )),
    }
}

/// Validate the spelling and uniqueness of a generic parameter name.
pub fn validate_type_parameter<'a>(
    name: &str,
    mut existing: impl Iterator<Item = &'a str>,
) -> Result<(), String> {
    if !matches!(name.as_bytes(), [b'A'..=b'Z']) {
        return Err("type parameters are single uppercase letters, e.g. 'T'".into());
    }
    if existing.any(|previous| previous == name) {
        return Err(format!("duplicate type parameter '{name}'"));
    }
    Ok(())
}

pub(super) fn skip_single_bound(tokens: &[Token], start: usize) -> usize {
    let Some(token) = tokens.get(start) else {
        return start;
    };
    if matches!(&token.kind, Kind::Ident(name) if matches!(name.as_str(), "Fn" | "FnMut" | "FnOnce"))
        && tokens
            .get(start + 1)
            .is_some_and(|next| next.kind == Kind::LParen)
    {
        let mut pos = delimited_body_end(tokens, start + 2, Kind::LParen, Kind::RParen)
            .unwrap_or_else(|end| end);
        if tokens.get(pos).is_some_and(|next| next.kind == Kind::Arrow) {
            pos += 1;
            let mut paren = 0usize;
            let mut bracket = 0usize;
            while let Some(tok) = tokens.get(pos) {
                match tok.kind {
                    Kind::LParen => paren += 1,
                    Kind::RParen => {
                        if paren == 0 {
                            break;
                        }
                        paren -= 1;
                    }
                    Kind::LBracket => bracket += 1,
                    Kind::RBracket => {
                        if bracket == 0 && paren == 0 {
                            break;
                        }
                        bracket = bracket.saturating_sub(1);
                    }
                    Kind::Plus | Kind::Comma if paren == 0 && bracket == 0 => break,
                    Kind::Eof => break,
                    _ => {}
                }
                pos += 1;
            }
        }
        return pos;
    }
    start + 1
}

/// Read the bounds following a colon in source order. Each item includes the
/// token index of the bound; an invalid name ends the sequence.
pub fn type_bound_tokens(tokens: &[Token], mut index: usize) -> impl Iterator<Item = (usize, &Token)> {
    let mut finished = false;
    std::iter::from_fn(move || {
        if finished {
            return None;
        }
        let token = tokens.get(index)?;
        let bound = (index, token);
        let next = skip_single_bound(tokens, index);
        if matches!(token.kind, Kind::Ident(_))
            && tokens
                .get(next)
                .is_some_and(|next| next.kind == Kind::Plus)
        {
            index = next + 1;
        } else {
            finished = true;
        }
        Some(bound)
    })
}

pub(crate) fn expression_type_arguments(
    file: &str,
    source: &str,
    tokens: &[Token],
    start: usize,
) -> Result<(Vec<Range<usize>>, usize), Diagnostic> {
    let mut parser = DeclarationParser {
        file,
        source,
        tokens,
        pos: start + 1,
    };
    let arguments = crate::parse_comma_list(
        &mut parser,
        |parser, _| parser.ty(&[Kind::Comma, Kind::RBracket], false),
        |parser| parser.consume(Kind::Comma),
    )?;
    if !parser.consume(Kind::RBracket) {
        return Err(parser.error("expected ']' after type arguments"));
    }
    Ok((arguments, parser.pos))
}
