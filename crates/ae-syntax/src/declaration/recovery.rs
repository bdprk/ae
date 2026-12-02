use crate::{Diagnostic, Kind, Token};

use super::parser::DeclarationParser;
use super::{brace_body_end, Declaration};

#[derive(Debug)]
pub struct RecoveredDeclarations {
    pub declarations: Vec<Declaration>,
    pub diagnostics: Vec<Diagnostic>,
}

const MAX_DECLARATION_DIAGNOSTICS: usize = 32;

/// Continue at the next top-level declaration after a syntax error.
/// Recovery is bounded to 32 diagnostics and does not enter brace bodies.
pub fn recover_declarations(file: &str, source: &str) -> RecoveredDeclarations {
    let mut result = RecoveredDeclarations {
        declarations: Vec::new(),
        diagnostics: Vec::new(),
    };
    let tokens = match crate::lex_recovered(source) {
        crate::LexOutcome::Clean(tokens) => tokens,
        crate::LexOutcome::Recovered(tokens, errors) => {
            result.diagnostics = errors
                .into_iter()
                .take(MAX_DECLARATION_DIAGNOSTICS)
                .map(|error| diagnostic_in_file(file, error))
                .collect();
            tokens
        }
        crate::LexOutcome::Fatal(errors) => {
            result.diagnostics = errors
                .into_iter()
                .take(MAX_DECLARATION_DIAGNOSTICS)
                .map(|error| diagnostic_in_file(file, error))
                .collect();
            return result;
        }
    };
    let mut parser = DeclarationParser {
        file,
        source,
        tokens: &tokens,
        pos: 0,
    };
    match crate::module::parse_use_headers(file, source, &tokens) {
        Ok(imports) => parser.pos = imports.body_start,
        Err(_) if result.diagnostics.len() == MAX_DECLARATION_DIAGNOSTICS => return result,
        Err(error) => {
            // Start recovery at the rejected header token so a missing
            // semicolon cannot hide the declaration that follows it.
            if let Some(label) = &error.primary {
                parser.pos = tokens.partition_point(|token| token.offset < label.span.range.start);
            }
            result.diagnostics.push(error);
            parser.synchronize(0);
        }
    }
    recover_declaration_body(&mut parser, &mut result);
    result
}

/// Recover declaration syntax from the existing module token stream.
pub fn recover_declaration_tokens(
    file: &str,
    source: &str,
    tokens: &[Token],
    body_start: usize,
) -> RecoveredDeclarations {
    let mut parser = DeclarationParser {
        file,
        source,
        tokens,
        pos: body_start,
    };
    let mut result = RecoveredDeclarations {
        declarations: Vec::new(),
        diagnostics: Vec::new(),
    };
    recover_declaration_body(&mut parser, &mut result);
    result
}

fn recover_declaration_body(
    parser: &mut DeclarationParser<'_>,
    result: &mut RecoveredDeclarations,
) {
    while result.diagnostics.len() < MAX_DECLARATION_DIAGNOSTICS
        && parser.current().kind != Kind::Eof
    {
        let start = parser.pos;
        match parser.declaration() {
            Ok(declaration) => result.declarations.push(declaration),
            Err(error) => {
                result.diagnostics.push(error);
                if result.diagnostics.len() == MAX_DECLARATION_DIAGNOSTICS {
                    break;
                }
                parser.synchronize(start);
            }
        }
    }
}

pub(super) fn diagnostic_in_file(file: &str, mut error: Diagnostic) -> Diagnostic {
    if let Some(label) = &mut error.primary {
        label.span.file = Some(file.to_owned());
    }
    error
}

impl<'a> DeclarationParser<'a> {
    pub(super) fn synchronize(&mut self, start: usize) {
        // A failed declaration may already have consumed a brace opener.
        // Restart at its first token to skip complete bodies consistently.
        let mut index = start;
        let failed_keyword = start
            + usize::from(matches!(
                &self.tokens[start].kind, Kind::Ident(name) if name == "pub"
            ));
        loop {
            let token = &self.tokens[index];
            match &token.kind {
                Kind::Eof => break,
                Kind::LBrace => {
                    index = brace_body_end(self.tokens, index + 1).unwrap_or_else(|end| end);
                    continue;
                }
                Kind::Struct
                | Kind::Enum
                | Kind::Trait
                | Kind::Impl
                | Kind::Fn
                | Kind::Unsafe
                | Kind::Extern
                | Kind::Hash
                    if index > failed_keyword && index >= self.pos =>
                {
                    let next = self.tokens.get(index + 1).map(|next| &next.kind);
                    let starts_declaration = match token.kind {
                        Kind::Fn => matches!(next, Some(Kind::Ident(_))),
                        Kind::Unsafe => matches!(next, Some(Kind::Fn)),
                        Kind::Extern => matches!(next, Some(Kind::Text(_))),
                        Kind::Hash => matches!(next, Some(Kind::LBracket)),
                        _ => true,
                    };
                    if starts_declaration {
                        if index > start
                            && matches!(&self.tokens[index - 1].kind, Kind::Ident(name) if name == "pub")
                        {
                            index -= 1;
                        }
                        break;
                    }
                }
                _ => {}
            }
            index += 1;
        }
        self.pos = index;
    }
}
