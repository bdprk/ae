use std::ops::Range;

use crate::{Diagnostic, Kind, Token};

use super::attributes::{parse_declaration_attributes, parse_extern_function_prefix};
use super::recovery::diagnostic_in_file;
use super::types::skip_single_bound;
use super::{
    brace_body_end, pointer_mutability, type_bound_tokens, validate_type_parameter, Declaration,
    DeclarationAttribute, DeclarationKind, EnumVariant, TraitMethod, TypeParameter, TypedName,
    MAX_FUNCTION_PARAMETERS, MAX_TYPE_PARAMETERS,
};

/// Read top-level declaration boundaries in a source fragment.
/// Type spellings and function bodies are retained as source ranges.
pub fn parse_declarations(file: &str, source: &str) -> Result<Vec<Declaration>, Diagnostic> {
    let tokens = declaration_tokens(file, source)?;
    let imports = crate::module::parse_use_headers(file, source, &tokens)?;
    parse_declaration_tokens(file, source, &tokens, imports.body_start)
}

/// Read declarations from lexer-produced tokens ending in EOF. Start at the
/// module body index returned by the import-header parser.
pub fn parse_declaration_tokens(
    file: &str,
    source: &str,
    tokens: &[Token],
    body_start: usize,
) -> Result<Vec<Declaration>, Diagnostic> {
    let mut parser = DeclarationParser {
        file,
        source,
        tokens,
        pos: body_start,
    };
    let mut declarations = Vec::new();
    while parser.current().kind != Kind::Eof {
        declarations.push(parser.declaration()?);
    }
    Ok(declarations)
}

/// Expand an impl body using the original tokens and their absolute ranges.
/// The start index points just after the impl's opening brace.
pub fn parse_impl_method_tokens(
    file: &str,
    source: &str,
    tokens: &[Token],
    start: usize,
) -> Result<Vec<Declaration>, Diagnostic> {
    let mut parser = DeclarationParser {
        file,
        source,
        tokens,
        pos: start,
    };
    let mut methods = Vec::new();
    while parser.current().kind != Kind::RBrace {
        methods.push(parser.declaration()?);
    }
    Ok(methods)
}

fn declaration_tokens(file: &str, source: &str) -> Result<Vec<Token>, Diagnostic> {
    crate::lex_diagnostic(source).map_err(|error| diagnostic_in_file(file, error))
}

pub(super) struct DeclarationParser<'a> {
    pub(super) file: &'a str,
    pub(super) source: &'a str,
    pub(super) tokens: &'a [Token],
    pub(super) pos: usize,
}

impl<'a> DeclarationParser<'a> {
    pub(super) fn current(&self) -> &Token {
        &self.tokens[self.pos]
    }

    pub(super) fn error(&self, message: &str) -> Diagnostic {
        let token = self.current();
        crate::diagnostic_range(self.file, self.source, token.offset..token.end, message)
    }

    pub(super) fn take(&mut self, expected: Kind) -> Result<(), Diagnostic> {
        crate::expect_token(self.file, self.source, self.current(), expected)?;
        self.pos += 1;
        Ok(())
    }

    pub(super) fn identifier(&mut self) -> Result<&'a str, Diagnostic> {
        let name = crate::parse_identifier(self.file, self.source, &self.tokens[self.pos])?;
        self.pos += 1;
        Ok(name)
    }

    pub(super) fn consume(&mut self, kind: Kind) -> bool {
        if self.current().kind != kind {
            return false;
        }
        self.pos += 1;
        true
    }

    pub(super) fn ty(&mut self, stops: &[Kind], fields: bool) -> Result<Range<usize>, Diagnostic> {
        let start = self.pos;
        let mut closing = Vec::new();
        loop {
            let kind = &self.current().kind;
            if closing.is_empty()
                && (stops.contains(kind) || (fields && self.pos > start && self.at_field_name()))
            {
                break;
            }
            match kind {
                Kind::LParen => closing.push(Kind::RParen),
                Kind::LBracket => closing.push(Kind::RBracket),
                Kind::RParen | Kind::RBracket if closing.last() == Some(kind) => {
                    closing.pop();
                }
                Kind::Fn
                    if matches!(
                        self.tokens.get(self.pos + 1).map(|token| &token.kind),
                        Some(Kind::LParen)
                    ) => {}
                Kind::Impl if self.pos == start => {}
                Kind::Semi if closing.last() == Some(&Kind::RBracket) => {}
                Kind::Star => {
                    self.pos += 1;
                    pointer_mutability(self.file, self.source, self.current())?;
                }
                Kind::Ident(_)
                | Kind::Number(_)
                | Kind::Amp
                | Kind::Const
                | Kind::Mut
                | Kind::Arrow
                | Kind::Comma => {}
                _ => return Err(self.error("unexpected token in type spelling")),
            }
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.error("expected a type"));
        }
        Ok(self.tokens[start].offset..self.tokens[self.pos - 1].end)
    }

    fn at_field_name(&self) -> bool {
        matches!(self.current().kind, Kind::Ident(_))
            && matches!(
                self.tokens.get(self.pos + 1).map(|token| &token.kind),
                Some(Kind::Colon)
            )
    }

    /// The receiver spellings of an impl method: `self`, `&self`, `&mut
    /// self`. None of them carries a type spelling — the impl target types
    /// the receiver — so `TypedName::ty` stays an empty range. A leading
    /// `&` can only start a receiver here (a borrowed parameter is written
    /// `name: &Type`), which mirrors the compiler's own parameter rule
    /// (ADR-0184); `self: Type` rewinds into the plain typed-parameter
    /// path, where the compiler owns the rejection.
    fn receiver(&mut self) -> Result<Option<TypedName>, Diagnostic> {
        const RECEIVER_HINT: &str = "write '&self' or '&mut self' to borrow the receiver; any other borrowed parameter is written 'name: &Type' or 'name: &mut Type'";
        if self.consume(Kind::Amp) {
            let mutable = self.consume(Kind::Mut);
            let token = self.current();
            let Kind::Ident(name) = &token.kind else {
                return Err(self.error(RECEIVER_HINT));
            };
            if name != "self" {
                return Err(self.error(RECEIVER_HINT));
            }
            let (name_range, end) = (token.offset..token.end, token.end);
            self.pos += 1;
            return Ok(Some(TypedName {
                borrowed_receiver: true,
                name: "self".to_owned(),
                name_range,
                mutable,
                ty: end..end,
            }));
        }
        let token = self.current();
        if let Kind::Ident(name) = &token.kind
            && name == "self"
            && !matches!(
                self.tokens.get(self.pos + 1).map(|next| &next.kind),
                Some(Kind::Colon)
            )
        {
            let (name_range, end) = (token.offset..token.end, token.end);
            self.pos += 1;
            return Ok(Some(TypedName {
                borrowed_receiver: false,
                name: "self".to_owned(),
                name_range,
                mutable: false,
                ty: end..end,
            }));
        }
        Ok(None)
    }

    fn typed_names(&mut self, close: Kind, fields: bool) -> Result<Vec<TypedName>, Diagnostic> {
        let mut names = Vec::new();
        while self.current().kind != close {
            if !fields && names.len() >= MAX_FUNCTION_PARAMETERS {
                return Err(self.error(&format!(
                    "function parameter limit exceeded ({MAX_FUNCTION_PARAMETERS})"
                )));
            }
            if !fields
                && names.is_empty()
                && let Some(receiver) = self.receiver()?
            {
                names.push(receiver);
                if self.consume(Kind::Comma) {
                    continue;
                }
                break;
            }
            let mutable = !fields && self.consume(Kind::Var);
            let token = self.current();
            let name_range = token.offset..token.end;
            let name = self.identifier()?.to_owned();
            self.take(Kind::Colon)?;
            let ty = if fields {
                self.ty(&[Kind::Comma, Kind::RBrace], true)?
            } else {
                self.ty(&[Kind::Comma, Kind::RParen, Kind::LBrace], false)?
            };
            names.push(TypedName {
                borrowed_receiver: false,
                name,
                name_range,
                mutable,
                ty,
            });
            if !self.consume(Kind::Comma) && !(fields && self.at_field_name()) {
                break;
            }
            if !fields && self.current().kind == close {
                return Err(self.error("expected a parameter after ','"));
            }
        }
        Ok(names)
    }

    fn enum_variants(&mut self) -> Result<Vec<EnumVariant>, Diagnostic> {
        let mut variants = Vec::new();
        while !self.consume(Kind::RBrace) {
            let start = self.current().offset;
            let name = self.identifier()?.to_owned();
            let mut payload = Vec::new();
            if self.consume(Kind::LParen) && !self.consume(Kind::RParen) {
                loop {
                    payload.push(self.ty(&[Kind::Comma, Kind::RParen], false)?);
                    if !self.consume(Kind::Comma) {
                        break;
                    }
                }
                if !self.consume(Kind::RParen) {
                    return Err(self.error("expected ')' after enum payload"));
                }
            }
            variants.push(EnumVariant {
                name,
                payload,
                range: start..self.tokens[self.pos - 1].end,
            });
            self.consume(Kind::Comma);
        }
        Ok(variants)
    }

    fn attributes(&mut self) -> Result<Vec<DeclarationAttribute>, Diagnostic> {
        let (attributes, end) =
            parse_declaration_attributes(self.file, self.source, self.tokens, self.pos)?;
        self.pos = end;
        Ok(attributes)
    }

    fn opaque_body(&mut self) -> Result<usize, Diagnostic> {
        let start = self.current().offset;
        self.take(Kind::LBrace)?;
        match brace_body_end(self.tokens, self.pos) {
            Ok(end) => {
                self.pos = end;
                Ok(start)
            }
            Err(end) => {
                self.pos = end;
                Err(self.error("expected '}' before end of file"))
            }
        }
    }

    fn trait_body(&mut self) -> Result<Vec<TraitMethod>, Diagnostic> {
        self.take(Kind::LBrace)?;
        let mut methods = Vec::new();
        while self.current().kind != Kind::RBrace {
            if self.current().kind == Kind::Eof {
                return Err(self.error("expected '}' before end of file"));
            }
            let method_start = self.current().offset;
            self.take(Kind::Fn)?;
            let name_pos = self.pos;
            let name = self.identifier()?.to_owned();
            let name_range = self.tokens[name_pos].offset..self.tokens[name_pos].end;
            self.take(Kind::LParen)?;
            let mut parameters = Vec::new();
            if self.current().kind != Kind::RParen {
                loop {
                    if parameters.len() >= 8 {
                        return Err(self.error("trait method parameter limit exceeded (8)"));
                    }
                    // The trait's receiver is written like any other: `self`,
                    // `&self` or `&mut self`. It carries no type spelling — the
                    // impl names the concrete type — so the range stays empty
                    // and the resolver treats it as a bare receiver (ADR-0251).
                    if parameters.is_empty()
                        && let Some(receiver) = self.receiver()?
                    {
                        parameters.push(receiver);
                        if self.current().kind != Kind::Comma {
                            break;
                        }
                        self.pos += 1;
                        continue;
                    }
                    let parameter_pos = self.pos;
                    let parameter = self.identifier()?.to_owned();
                    let parameter_range =
                        self.tokens[parameter_pos].offset..self.tokens[parameter_pos].end;
                    self.take(Kind::Colon)?;
                    let ty = self.ty(&[Kind::Comma, Kind::RParen], false)?;
                    parameters.push(TypedName {
                        borrowed_receiver: false,
                        name: parameter,
                        name_range: parameter_range,
                        mutable: false,
                        ty,
                    });
                    if self.current().kind != Kind::Comma {
                        break;
                    }
                    self.pos += 1;
                }
            }
            self.take(Kind::RParen)?;
            self.take(Kind::Arrow)?;
            let returns = self.ty(&[Kind::Semi], false)?;
            self.take(Kind::Semi)?;
            let end = self.tokens[self.pos - 1].end;
            methods.push(TraitMethod {
                name,
                name_range,
                parameters,
                returns,
                range: method_start..end,
            });
        }
        self.take(Kind::RBrace)?;
        Ok(methods)
    }

    pub(super) fn declaration(&mut self) -> Result<Declaration, Diagnostic> {
        let start = self.current().offset;
        // The attribute may precede or follow `pub`: `#[repr(C)] pub struct`
        // is the natural spelling, and `pub #[repr(C)] struct` stays legal.
        let mut attributes = self.attributes()?;
        let public = if matches!(&self.current().kind, Kind::Ident(name) if name == "pub") {
            self.pos += 1;
            // The attribute may follow `pub` too (`pub #[repr(C)] struct`):
            // re-read the attribute list so both spellings reach the checks.
            attributes.extend(self.attributes()?);
            true
        } else {
            false
        };
        let attribute = attributes.first().cloned();
        for attr in &attributes {
            match attr {
                DeclarationAttribute::ReprC if self.current().kind != Kind::Struct => {
                    return Err(self.error("'#[repr(C)]' applies to a struct declaration"));
                }
                DeclarationAttribute::NoMangle if self.current().kind != Kind::Extern => {
                    return Err(
                        self.error("'#[no_mangle]' applies to an extern function definition")
                    );
                }
                DeclarationAttribute::DeriveCopy
                    if !matches!(self.current().kind, Kind::Struct | Kind::Enum) =>
                {
                    return Err(
                        self.error("'#[derive(Copy)]' applies to a struct or enum declaration")
                    );
                }
                _ => {}
            }
        }
        let unsafe_fn = self.consume(Kind::Unsafe);
        let abi = if !unsafe_fn && self.current().kind == Kind::Extern {
            let (abi, next) =
                parse_extern_function_prefix(self.file, self.source, self.tokens, self.pos)?;
            self.pos = next;
            Some(abi.to_owned())
        } else {
            None
        };
        if unsafe_fn && self.current().kind != Kind::Fn {
            return Err(self.error("expected 'fn' after function qualifier"));
        }
        let keyword = if abi.is_some() {
            Kind::Fn
        } else {
            let keyword = match self.current().kind {
                Kind::Fn => Kind::Fn,
                Kind::Struct => Kind::Struct,
                Kind::Enum => Kind::Enum,
                Kind::Trait => Kind::Trait,
                Kind::Impl => Kind::Impl,
                _ => return Err(self.error("expected a top-level declaration")),
            };
            self.pos += 1;
            keyword
        };
        let name = self.identifier()?.to_owned();
        let mut type_parameters: Vec<TypeParameter> = Vec::new();
        if self.consume(Kind::LBracket) {
            loop {
                if type_parameters.len() >= MAX_TYPE_PARAMETERS {
                    return Err(self.error("type parameter limit exceeded (8)"));
                }
                let name = self.identifier()?.to_owned();
                validate_type_parameter(
                    &name,
                    type_parameters
                        .iter()
                        .map(|parameter| parameter.name.as_str()),
                )
                .map_err(|message| self.error(&message))?;
                let mut bounds = Vec::new();
                if self.consume(Kind::Colon) {
                    for (index, token) in type_bound_tokens(self.tokens, self.pos) {
                        self.pos = index;
                        let Kind::Ident(bound) = &token.kind else {
                            return Err(self.error("expected identifier").with_code("E0010"));
                        };
                        let next = skip_single_bound(self.tokens, index);
                        if next > index + 1 {
                            let end_offset = self.tokens[next - 1].end;
                            bounds.push(self.source[token.offset..end_offset].to_owned());
                        } else {
                            bounds.push(bound.clone());
                        }
                        self.pos = next;
                    }
                }
                type_parameters.push(TypeParameter { name, bounds });
                if !self.consume(Kind::Comma) {
                    break;
                }
            }
            if !self.consume(Kind::RBracket) {
                return Err(self.error("expected ']' after type parameters"));
            }
        }

        let (kind, body_start) = if keyword == Kind::Fn {
            self.take(Kind::LParen)?;
            let parameters = self.typed_names(Kind::RParen, false)?;
            self.take(Kind::RParen)?;
            let foreign = abi.is_some();
            let exposes_body = attribute == Some(DeclarationAttribute::NoMangle);
            let returns = if name == "main" {
                if foreign {
                    return Err(self.error("main cannot be an extern declaration"));
                }
                if !type_parameters.is_empty() {
                    return Err(self.error("main cannot be generic"));
                }
                if !parameters.is_empty() {
                    return Err(self.error("main cannot have parameters"));
                }
                None
            } else if foreign || self.current().kind == Kind::Arrow {
                self.take(Kind::Arrow)?;
                let stops = if foreign {
                    &[Kind::LBrace, Kind::Semi][..]
                } else {
                    &[Kind::LBrace][..]
                };
                Some(self.ty(stops, false)?)
            } else {
                None
            };
            if foreign && !exposes_body {
                crate::expect_token(self.file, self.source, self.current(), Kind::Semi)?;
            }
            let function = DeclarationKind::Function {
                parameters,
                returns,
                unsafe_fn,
                abi,
            };
            if foreign && self.current().kind == Kind::Semi {
                if exposes_body {
                    return Err(self.error("'#[no_mangle]' requires a function body"));
                }
                self.pos += 1;
                let end = self.tokens[self.pos - 1].end;
                return Ok(Declaration {
                    attribute,
                    attributes: attributes.clone(),
                    public,
                    name,
                    type_parameters,
                    kind: function,
                    range: start..end,
                    body: None,
                });
            }
            let body_start = self.opaque_body()?;
            (function, body_start)
        } else if keyword == Kind::Trait {
            let body_start = self.current().offset;
            let methods = self.trait_body()?;
            (DeclarationKind::Trait { methods }, body_start)
        } else if keyword == Kind::Impl {
            // Without a 'for' clause the declaration name is the inherent
            // implementation target. With one, it names the trait.
            let target = if self.consume(Kind::For) {
                Some(self.ty(&[Kind::LBrace], false)?)
            } else {
                None
            };
            (DeclarationKind::Impl { target }, self.opaque_body()?)
        } else if keyword == Kind::Enum {
            let body_start = self.current().offset;
            self.take(Kind::LBrace)?;
            let variants = self.enum_variants()?;
            (DeclarationKind::Enum { variants }, body_start)
        } else {
            let body_start = self.current().offset;
            self.take(Kind::LBrace)?;
            let fields = self.typed_names(Kind::RBrace, true)?;
            if !self.consume(Kind::RBrace) {
                return Err(self.error("expected '}' after fields"));
            }
            (DeclarationKind::Struct { fields }, body_start)
        };
        let end = self.tokens[self.pos - 1].end;
        Ok(Declaration {
            attribute,
            attributes,
            public,
            name,
            type_parameters,
            kind,
            range: start..end,
            body: Some(body_start..end),
        })
    }
}
