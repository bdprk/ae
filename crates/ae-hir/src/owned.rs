//! Owned HIR representation decoupled from AST lifetimes (AE-重构方案 §4.2 / Phase 3).
//!
//! Edition normalization happens when lowering `ae-syntax` into `OwnedHirModule`
//! so downstream passes (`ae-typeck`, `ae-mir`, backends) never inspect `Edition`.

use std::ops::Range;

use ae_syntax::declaration::{Declaration, DeclarationKind};

use crate::{DefId, Edition, HirId};

/// Self-contained HIR module owning all normalized item metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedHirModule {
    pub file: String,
    pub edition: Edition,
    pub imports: Vec<OwnedHirImport>,
    pub items: Vec<OwnedHirItem>,
}

/// Normalized import path (Edition 2026 string paths are rewritten to structured form).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedHirImport {
    pub id: HirId,
    pub normalized_path: String,
    pub span: Range<usize>,
}

/// Owned top-level item header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedHirItem {
    pub id: HirId,
    pub def: Option<DefId>,
    pub kind: OwnedHirItemKind,
    pub name: String,
    pub span: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnedHirItemKind {
    Function,
    Struct,
    Enum,
    Trait,
    Impl,
}

/// Lower a parsed syntax declaration list into an owned, edition-normalized HIR module.
pub fn lower_owned_module(
    file: impl Into<String>,
    edition: Edition,
    imports: &[(String, Range<usize>)],
    declarations: &[Declaration],
) -> OwnedHirModule {
    let mut next_id = 0u32;
    let mut alloc_id = || {
        let id = HirId(next_id);
        next_id += 1;
        id
    };

    let normalized_imports = imports
        .iter()
        .map(|(raw, span)| OwnedHirImport {
            id: alloc_id(),
            normalized_path: edition.normalize_import_path(raw),
            span: span.clone(),
        })
        .collect();

    let mut items = Vec::with_capacity(declarations.len());
    for decl in declarations {
        let kind = match &decl.kind {
            DeclarationKind::Function { .. } => OwnedHirItemKind::Function,
            DeclarationKind::Struct { .. } => OwnedHirItemKind::Struct,
            DeclarationKind::Enum { .. } => OwnedHirItemKind::Enum,
            DeclarationKind::Trait { .. } => OwnedHirItemKind::Trait,
            DeclarationKind::Impl { .. } => OwnedHirItemKind::Impl,
            _ => continue,
        };
        items.push(OwnedHirItem {
            id: alloc_id(),
            def: None,
            kind,
            name: decl.name.clone(),
            span: decl.range.clone(),
        });
    }

    OwnedHirModule {
        file: file.into(),
        edition,
        imports: normalized_imports,
        items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_hir_normalizes_edition_2026_imports() {
        let module = lower_owned_module(
            "main.ae",
            Edition::E2026,
            &[("std/std/fs.ae".to_owned(), 0..15)],
            &[],
        );
        assert_eq!(module.imports.len(), 1);
        assert_eq!(module.imports[0].normalized_path, "std::os::fs");
    }
}
