use crate::{Diagnostic, Kind, Token};

use super::parser::DeclarationParser;
use super::DeclarationAttribute;

/// Parse an optional declaration attribute and return the next token index.
pub fn parse_declaration_attribute(
    file: &str,
    source: &str,
    tokens: &[Token],
    start: usize,
) -> Result<(Option<DeclarationAttribute>, usize), Diagnostic> {
    let mut parser = DeclarationParser {
        file,
        source,
        tokens,
        pos: start,
    };
    if !parser.consume(Kind::Hash) {
        return Ok((None, start));
    }
    parser.take(Kind::LBracket)?;
    let attribute = match parser.identifier()? {
        "repr" => {
            parser.take(Kind::LParen)?;
            let inner = parser.identifier()?;
            if inner != "C" {
                return Err(parser.error(&format!(
                    "only '#[repr(C)]' is supported, found '#[repr({inner})]'"
                )));
            }
            parser.take(Kind::RParen)?;
            DeclarationAttribute::ReprC
        }
        "no_mangle" => DeclarationAttribute::NoMangle,
        "deprecated" => DeclarationAttribute::Deprecated,
        "stable" => DeclarationAttribute::Stable,
        "unstable" => DeclarationAttribute::Unstable,
        "derive" => {
            parser.take(Kind::LParen)?;
            let inner = parser.identifier()?;
            if inner != "Copy" {
                return Err(parser.error(&format!(
                    "only '#[derive(Copy)]' is supported, found '#[derive({inner})]'"
                )));
            }
            parser.take(Kind::RParen)?;
            DeclarationAttribute::DeriveCopy
        }
        other => {
            return Err(parser.error(&format!(
                "unknown attribute '{other}'; supported attributes are '#[repr(C)]', '#[no_mangle]', '#[derive(Copy)]', '#[deprecated]', '#[stable]', and '#[unstable]'"
            )));
        }
    };
    parser.take(Kind::RBracket)?;
    Ok((Some(attribute), parser.pos))
}

/// Parse zero or more stacked declaration attributes and return the next token index.
pub fn parse_declaration_attributes(
    file: &str,
    source: &str,
    tokens: &[Token],
    mut start: usize,
) -> Result<(Vec<DeclarationAttribute>, usize), Diagnostic> {
    let mut attributes = Vec::new();
    loop {
        let (attribute, next) = parse_declaration_attribute(file, source, tokens, start)?;
        match attribute {
            Some(attr) => {
                attributes.push(attr);
                start = next;
            }
            None => return Ok((attributes, start)),
        }
    }
}

/// Parse an extern function prefix and return its ABI and following token index.
/// The cursor must point to the `extern` keyword in a lexer-produced token stream.
pub fn parse_extern_function_prefix<'a>(
    file: &str,
    source: &str,
    tokens: &'a [Token],
    start: usize,
) -> Result<(&'a str, usize), Diagnostic> {
    let mut parser = DeclarationParser {
        file,
        source,
        tokens,
        pos: start,
    };
    if !parser.consume(Kind::Extern) {
        return Err(parser.error("expected 'extern'"));
    }
    let Kind::Text(abi) = &tokens[parser.pos].kind else {
        return Err(parser.error(&format!(
            "expected the ABI string \"C\", found {:?}",
            parser.current().kind
        )));
    };
    parser.pos += 1;
    if abi != "C" {
        return Err(parser.error("only the C ABI is supported; write extern \"C\" fn"));
    }
    parser.take(Kind::Fn)?;
    Ok((abi, parser.pos))
}
