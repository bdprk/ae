use ae_span::Diagnostic;

use crate::{Kind, Token, diagnostic_range};

pub struct UseHeaders {
    pub paths: Vec<String>,
    pub body_start: usize,
}

/// Parse either spelling for edition-neutral tooling and declaration collection.
/// The package loader applies the edition restriction before following imports.
pub fn parse_use_headers(
    file: &str,
    source: &str,
    tokens: &[Token],
) -> Result<UseHeaders, Diagnostic> {
    parse_module_imports(file, source, tokens, true)
}

/// Edition 2027 also accepts the module paths emitted by `ae fix`.
/// Both spellings yield the same loader key and retain the original token offsets.
pub fn parse_module_imports(
    file: &str,
    source: &str,
    tokens: &[Token],
    structured: bool,
) -> Result<UseHeaders, Diagnostic> {
    let mut paths = Vec::new();
    let mut pos = 0;
    let error = |index: usize, message| {
        let range = tokens
            .get(index)
            .map(|token| token.offset..token.end)
            .unwrap_or(0..0);
        diagnostic_range(file, source, range, message)
    };
    while matches!(tokens.get(pos).map(|token| &token.kind), Some(Kind::Use)) {
        pos += 1;
        let path = match tokens.get(pos).map(|token| &token.kind) {
            Some(Kind::Text(path)) => {
                pos += 1;
                path.clone()
            }
            Some(Kind::Ident(name)) if structured && name == "std" => {
                pos += 1;
                let mut parts = Vec::new();
                while matches!(tokens.get(pos).map(|t| &t.kind), Some(Kind::ColonColon)) {
                    pos += 1;
                    let Some(Kind::Ident(segment)) = tokens.get(pos).map(|t| &t.kind) else {
                        return Err(error(pos, "expected a module name after '::'"));
                    };
                    parts.push(segment.as_str());
                    pos += 1;
                }
                match parts.as_slice() {
                    [] | ["core" | "alloc" | "os" | "net"] => {
                        return Err(error(pos, "expected a standard library module name"));
                    }
                    ["core" | "alloc" | "net", ..] | ["os", "sys"] => {
                        format!("std/{}.ae", parts.join("/"))
                    }
                    ["os", rest @ ..] => format!("std/std/{}.ae", rest.join("/")),
                    _ => format!("std/std/{}.ae", parts.join("/")),
                }
            }
            _ => return Err(error(pos, "expected a string path after 'use'")),
        };
        if !matches!(tokens.get(pos).map(|token| &token.kind), Some(Kind::Semi)) {
            return Err(error(pos, "expected ';' after 'use' path"));
        }
        paths.push(path);
        pos += 1;
    }
    Ok(UseHeaders {
        paths,
        body_start: pos,
    })
}

/// Find legacy container spellings in the declaration/body token slice, after
/// imports. The compiler and the migration command must agree on every edit.
pub fn legacy_containers(tokens: &[Token]) -> impl Iterator<Item = (&Token, &'static str)> {
    tokens.iter().enumerate().filter_map(move |(i, token)| {
        let Kind::Ident(name) = &token.kind else {
            return None;
        };
        if name == "vec" {
            return Some((token, "Vec"));
        }
        if name != "map" || !matches!(tokens.get(i + 1).map(|t| &t.kind), Some(Kind::LBracket)) {
            return None;
        }
        // map[K, V] has a top-level comma. map[index(a, b)] is an expression.
        let mut depth = 0usize;
        for next in &tokens[i + 1..] {
            match next.kind {
                Kind::LBracket | Kind::LParen | Kind::LBrace => depth += 1,
                Kind::RBracket | Kind::RParen | Kind::RBrace => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                Kind::Comma if depth == 1 => return Some((token, "Map")),
                _ => {}
            }
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_paths_preserve_the_body_and_are_edition_gated() {
        let src = r#"use std::os::sync::cancel; use std::fs; use std::core::utf8;
            use std::alloc::bytes; use std::net::tcp; use std::os::sys; use "@pkg"; fn main() {}"#;
        let tokens = crate::lex(src).unwrap();
        assert!(parse_module_imports("x", src, &tokens, false).is_err());
        let headers = parse_use_headers("x", src, &tokens).unwrap();
        assert_eq!(
            headers.paths,
            [
                "std/std/sync/cancel.ae",
                "std/std/fs.ae",
                "std/core/utf8.ae",
                "std/alloc/bytes.ae",
                "std/net/tcp.ae",
                "std/os/sys.ae",
                "@pkg"
            ]
        );
        assert_eq!(tokens[headers.body_start].kind, Kind::Fn);
    }

    #[test]
    fn incomplete_paths_are_rejected() {
        for src in [
            "use std;",
            "use std::os;",
            "use std::;",
            "use std::core::x",
            "use std::fs::;",
        ] {
            let tokens = crate::lex(src).unwrap();
            assert!(parse_use_headers("x", src, &tokens).is_err(), "{src}");
        }
    }

    #[test]
    fn commas_in_calls_do_not_make_indexes_into_types() {
        let tokens = crate::lex("map[index(1, 2)] map[string, vec[i64]]").unwrap();
        let names: Vec<_> = legacy_containers(&tokens).map(|(_, name)| name).collect();
        assert_eq!(names, ["Map", "Vec"]);
    }
}
