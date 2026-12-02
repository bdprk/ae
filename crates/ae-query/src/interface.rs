//! Import extraction and public-interface / summary fingerprinting.

use ae_span::Diagnostic;
use ae_syntax::declaration::{Declaration, DeclarationAttribute, DeclarationKind, TypedName};
use ae_syntax::module::parse_use_headers;
use ae_syntax::{Kind, LexOutcome, lex_recovered};

use crate::fingerprint::{Fingerprint, FingerprintHasher};
use crate::types::FileId;

pub(crate) fn extract_imports(path: &str, source: &str) -> Vec<String> {
    let tokens = match lex_recovered(source) {
        LexOutcome::Clean(tokens) | LexOutcome::Recovered(tokens, _) => tokens,
        LexOutcome::Fatal(_) => return Vec::new(),
    };
    match parse_use_headers(path, source, &tokens) {
        Ok(headers) => headers.paths,
        Err(_) => Vec::new(),
    }
}

pub(crate) fn fingerprint_parse_summary(
    source_fp: Fingerprint,
    path: &str,
    imports: &[String],
    declarations: &[Declaration],
    diagnostics: &[Diagnostic],
) -> Fingerprint {
    let mut hasher = FingerprintHasher::new();
    hasher.write_str("parse");
    hasher.write_u64(source_fp.0);
    hasher.write_str(path);
    hasher.write_usize(imports.len());
    for import in imports {
        hasher.write_str(import);
    }
    hasher.write_usize(declarations.len());
    for decl in declarations {
        hasher.write_bool(decl.public);
        hasher.write_str(&decl.name);
        hasher.write_usize(decl.range.start);
        hasher.write_usize(decl.range.end);
        if let Some(body) = &decl.body {
            hasher.write_bool(true);
            hasher.write_usize(body.start);
            hasher.write_usize(body.end);
        } else {
            hasher.write_bool(false);
        }
    }
    hasher.write_usize(diagnostics.len());
    for diag in diagnostics {
        hasher.write_str(&diag.message);
    }
    hasher.finish()
}

pub(crate) fn fingerprint_public_declarations(
    source: &str,
    declarations: &[Declaration],
) -> Fingerprint {
    let mut hasher = FingerprintHasher::new();
    hasher.write_str("public-interface");

    let public_decls: Vec<&Declaration> = declarations.iter().filter(|d| d.public).collect();
    hasher.write_usize(public_decls.len());

    for decl in public_decls {
        hasher.write_usize(decl.attributes.len());
        for attr in &decl.attributes {
            let tag: u8 = match attr {
                DeclarationAttribute::Deprecated => 4,
                DeclarationAttribute::Stable => 5,
                DeclarationAttribute::Unstable => 6,
                DeclarationAttribute::ReprC => 1,
                DeclarationAttribute::NoMangle => 2,
                DeclarationAttribute::DeriveCopy => 3,
            };
            hasher.write_raw(&[tag]);
        }
        hasher.write_str(&decl.name);
        hasher.write_usize(decl.type_parameters.len());
        for tp in &decl.type_parameters {
            hasher.write_str(&tp.name);
            hasher.write_usize(tp.bounds.len());
            for bound in &tp.bounds {
                hasher.write_str(bound);
            }
        }
        match &decl.kind {
            DeclarationKind::Function { parameters, returns, unsafe_fn, abi } => {
                hasher.write_raw(&[1]);
                hasher.write_bool(*unsafe_fn);
                match abi {
                    Some(abi_str) => {
                        hasher.write_bool(true);
                        hasher.write_str(abi_str);
                    }
                    None => hasher.write_bool(false),
                }
                hash_typed_names(&mut hasher, source, parameters);
                match returns {
                    Some(range) => {
                        hasher.write_bool(true);
                        hash_type_range(&mut hasher, source, range.clone());
                    }
                    None => hasher.write_bool(false),
                }
            }
            DeclarationKind::Struct { fields } => {
                hasher.write_raw(&[2]);
                hash_typed_names(&mut hasher, source, fields);
            }
            DeclarationKind::Enum { variants } => {
                hasher.write_raw(&[3]);
                hasher.write_usize(variants.len());
                for variant in variants {
                    hasher.write_str(&variant.name);
                    hasher.write_usize(variant.payload.len());
                    for payload_range in &variant.payload {
                        hash_type_range(&mut hasher, source, payload_range.clone());
                    }
                }
            }
            DeclarationKind::Trait { methods } => {
                hasher.write_raw(&[4]);
                hasher.write_usize(methods.len());
                for method in methods {
                    hasher.write_str(&method.name);
                    hash_typed_names(&mut hasher, source, &method.parameters);
                    hash_type_range(&mut hasher, source, method.returns.clone());
                }
            }
            DeclarationKind::Impl { target } => {
                hasher.write_raw(&[5]);
                match target {
                    Some(range) => {
                        hasher.write_bool(true);
                        hash_type_range(&mut hasher, source, range.clone());
                    }
                    None => hasher.write_bool(false),
                }
            }
        }
    }

    hasher.finish()
}

fn hash_typed_names(hasher: &mut FingerprintHasher, source: &str, items: &[TypedName]) {
    hasher.write_usize(items.len());
    for item in items {
        hasher.write_str(&item.name);
        hasher.write_bool(item.mutable);
        hash_type_range(hasher, source, item.ty.clone());
    }
}

fn hash_type_range(hasher: &mut FingerprintHasher, source: &str, range: std::ops::Range<usize>) {
    let slice = source.get(range).unwrap_or("");
    match lex_recovered(slice) {
        LexOutcome::Clean(tokens) | LexOutcome::Recovered(tokens, _) => {
            hasher.write_usize(tokens.len());
            for token in tokens {
                hash_token_kind(hasher, &token.kind);
            }
        }
        LexOutcome::Fatal(_) => {
            hasher.write_str(slice.trim());
        }
    }
}

fn hash_token_kind(hasher: &mut FingerprintHasher, kind: &Kind) {
    match kind {
        Kind::Ident(s) => {
            hasher.write_raw(&[1]);
            hasher.write_str(s);
        }
        Kind::Number(n) => {
            hasher.write_raw(&[2]);
            hasher.write_u64(*n as u64);
        }
        Kind::Float(f) => {
            hasher.write_raw(&[3]);
            hasher.write_u64(f.to_bits());
        }
        Kind::Text(s) => {
            hasher.write_raw(&[4]);
            hasher.write_str(s);
        }
        Kind::Char(c) => {
            hasher.write_raw(&[5]);
            hasher.write_u32(*c as u32);
        }
        other => {
            hasher.write_raw(&[6]);
            hasher.write_str(&format!("{other:?}"));
        }
    }
}

pub(crate) fn fingerprint_check_summary(
    parse_fp: Fingerprint,
    declaration_count: usize,
    diagnostic_count: usize,
    imported_interfaces: &[(FileId, Fingerprint)],
) -> Fingerprint {
    let mut hasher = FingerprintHasher::new();
    hasher.write_str("check");
    hasher.write_u64(parse_fp.0);
    hasher.write_usize(declaration_count);
    hasher.write_usize(diagnostic_count);
    hasher.write_usize(imported_interfaces.len());
    for &(file_id, fp) in imported_interfaces {
        hasher.write_u32(file_id.0);
        hasher.write_u64(fp.0);
    }
    hasher.finish()
}
