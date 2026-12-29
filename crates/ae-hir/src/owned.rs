//! Owned HIR representation decoupled from AST lifetimes (AE-重构方案 §4.2 / Phase 3).
//!
//! Edition normalization happens when lowering `ae-syntax` into `OwnedHirModule`
//! so downstream passes (`ae-typeck`, `ae-mir`, backends) never inspect `Edition`.

use std::ops::Range;

use ae_syntax::declaration::{Declaration, DeclarationKind};

use crate::body::OwnedFunction;
use crate::{DefId, Edition, HirId};

/// Self-contained HIR module owning all normalized item metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedHirModule {
    pub file: String,
    pub edition: Edition,
    pub imports: Vec<OwnedHirImport>,
    pub items: Vec<OwnedHirItem>,
    /// Local declarations and public names from this module's import closure.
    pub visible: std::collections::BTreeMap<String, DefId>,
    /// Names contributed by the prelude, shadowed by declarations and imports.
    pub(crate) result_aliases: &'static [(&'static str, &'static str)],
    pub source: String,
    pub functions: Vec<OwnedFunction>,
    pub traits: Vec<OwnedTrait>,
    pub implementations: Vec<TraitImpl>,
    pub enums: Vec<crate::body::OwnedEnum>,
    pub structs: Vec<crate::body::OwnedStruct>,
    /// First available id after all items and locals assigned by the resolver.
    pub definition_count: u32,
}

pub(crate) const RESULT_ALIASES: &[(&str, &str)] = &[
    ("IntResult", "i64"),
    ("WriteResult", "i64"),
    ("ReadResult", "string"),
    ("FloatResult", "f64"),
    ("BoolResult", "bool"),
    ("StatusResult", "()"),
];

impl OwnedHirModule {
    /// A preset names Result[success, string], never a new nominal type.
    pub fn result_alias(&self, name: &str) -> Option<&'static str> {
        if self.visible.contains_key(name) {
            return None;
        }
        self.result_aliases
            .iter()
            .find_map(|&(alias, ok)| (alias == name).then_some(ok))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedTrait {
    pub def: DefId,
    pub name: String,
    pub methods: Vec<TraitSignature>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraitSignature {
    pub name: String,
    pub params: Vec<String>,
    pub result: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraitImpl {
    pub name: String,
    pub target: String,
    pub methods: Vec<DefId>,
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
    pub public: bool,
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
        };
        items.push(OwnedHirItem {
            id: alloc_id(),
            def: None,
            public: decl.public,
            kind,
            name: decl.name.clone(),
            span: decl.range.clone(),
        });
    }

    OwnedHirModule {
        file: file.into(),
        edition,
        imports: normalized_imports,
        visible: Default::default(),
        result_aliases: if edition == Edition::E2027 {
            &[]
        } else {
            RESULT_ALIASES
        },
        items,
        source: String::new(),
        functions: Vec::new(),
        traits: Vec::new(),
        implementations: Vec::new(),
        enums: vec![],
        structs: vec![],
        definition_count: 0,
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
