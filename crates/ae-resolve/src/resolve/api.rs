use super::*;

pub fn resolve(module: &Module) -> Resolution {
    resolve_with_imports(module, &[])
}

/// Resolve one module against the modules its `use` headers pull in. Only
/// the imports' `pub` items become visible, and only under names the
/// entry module does not claim itself — a collision is the resolver's
/// neutral duplicate diagnostic, first registration wins. Imported defs
/// carry `imported: true` and ranges absolute to their own file. Variants
/// of imported enums are visible too (patterns reach them); imported impl
/// methods are not (dispatch is the type checker's business).
pub fn resolve_with_imports(module: &Module, imports: &[(String, Module)]) -> Resolution {
    match ae_syntax::lex_diagnostic(&module.source) {
        Ok(tokens) => resolve_with_tokens(module, imports, &tokens),
        Err(diagnostic) => {
            let mut resolution = resolve_with_tokens(module, imports, &[]);
            resolution.diagnostics.insert(0, diagnostic);
            resolution
        }
    }
}
