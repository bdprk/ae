//! LSP `DocumentSymbol` extraction and JSON serialization.

use std::collections::BTreeMap;

use ae_syntax::declaration::{Declaration, DeclarationKind};

use crate::json::JsonValue;
use crate::position::{LineIndex, Range};

/// Declaration / member kind surfaced for LSP document symbols.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LspSymbolKind {
    Function,
    Struct,
    Enum,
    Trait,
    Impl,
    Method,
    Field,
    EnumMember,
}

impl LspSymbolKind {
    /// Convert to the standard LSP `SymbolKind` integer code.
    #[must_use]
    pub const fn to_lsp_kind(self) -> u32 {
        match self {
            Self::Function => 12,
            Self::Struct => 23,
            Self::Enum => 10,
            Self::Trait => 11,
            Self::Impl => 5,
            Self::Method => 6,
            Self::Field => 8,
            Self::EnumMember => 22,
        }
    }
}

/// LSP document symbol with UTF-16 [`Range`]s and optional child symbols.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspDocumentSymbol {
    pub name: String,
    pub kind: LspSymbolKind,
    pub public: bool,
    pub detail: Option<String>,
    pub range: Range,
    pub selection_range: Range,
    pub body_range: Option<Range>,
    pub children: Vec<LspDocumentSymbol>,
}

impl LspDocumentSymbol {
    /// Serialize this symbol into an LSP 3.17 `DocumentSymbol` JSON object.
    #[must_use]
    pub fn to_json(&self) -> JsonValue {
        let mut obj = BTreeMap::new();
        obj.insert("name".to_owned(), JsonValue::String(self.name.clone()));
        obj.insert(
            "kind".to_owned(),
            JsonValue::Number(f64::from(self.kind.to_lsp_kind())),
        );
        obj.insert("range".to_owned(), self.range.to_json());
        obj.insert("selectionRange".to_owned(), self.selection_range.to_json());
        if let Some(detail) = &self.detail {
            obj.insert("detail".to_owned(), JsonValue::String(detail.clone()));
        }
        if !self.children.is_empty() {
            let children = self.children.iter().map(Self::to_json).collect();
            obj.insert("children".to_owned(), JsonValue::Array(children));
        }
        JsonValue::Object(obj)
    }
}

/// Serialize a slice of [`LspDocumentSymbol`]s into an LSP `DocumentSymbol[]` JSON array.
#[must_use]
pub fn symbols_to_lsp_json(symbols: &[LspDocumentSymbol]) -> JsonValue {
    JsonValue::Array(symbols.iter().map(LspDocumentSymbol::to_json).collect())
}

/// Extract hierarchical [`LspDocumentSymbol`]s from parsed top-level declarations.
#[must_use]
pub fn extract_document_symbols(
    text: &str,
    line_index: &LineIndex,
    declarations: &[Declaration],
) -> Vec<LspDocumentSymbol> {
    declarations
        .iter()
        .map(|decl| declaration_to_symbol(text, line_index, decl))
        .collect()
}

fn declaration_to_symbol(
    text: &str,
    line_index: &LineIndex,
    decl: &Declaration,
) -> LspDocumentSymbol {
    let full_range = line_index.offsets_to_range(text, decl.range.clone());
    let body_range = decl
        .body
        .as_ref()
        .map(|body| line_index.offsets_to_range(text, body.clone()));
    let selection_range = find_name_range(text, decl, line_index, full_range);
    let detail = if decl.public {
        Some("pub".to_owned())
    } else {
        None
    };

    let (kind, children) = match &decl.kind {
        DeclarationKind::Function { .. } => (LspSymbolKind::Function, Vec::new()),
        DeclarationKind::Struct { fields } => {
            let children = fields
                .iter()
                .map(|field| {
                    let field_end = field.ty.end.max(field.name_range.end);
                    let field_start = field.name_range.start.min(field_end);
                    let f_range = line_index.offsets_to_range(text, field_start..field_end);
                    let f_sel = clamp_range(
                        line_index.offsets_to_range(text, field.name_range.clone()),
                        f_range,
                    );
                    LspDocumentSymbol {
                        name: field.name.clone(),
                        kind: LspSymbolKind::Field,
                        public: false,
                        detail: None,
                        range: f_range,
                        selection_range: f_sel,
                        body_range: None,
                        children: Vec::new(),
                    }
                })
                .collect();
            (LspSymbolKind::Struct, children)
        }
        DeclarationKind::Enum { variants } => {
            let children = variants
                .iter()
                .map(|variant| {
                    let v_range = line_index.offsets_to_range(text, variant.range.clone());
                    let v_sel = find_subslice_range(
                        text,
                        variant.range.clone(),
                        &variant.name,
                        line_index,
                        v_range,
                    );
                    LspDocumentSymbol {
                        name: variant.name.clone(),
                        kind: LspSymbolKind::EnumMember,
                        public: false,
                        detail: None,
                        range: v_range,
                        selection_range: v_sel,
                        body_range: None,
                        children: Vec::new(),
                    }
                })
                .collect();
            (LspSymbolKind::Enum, children)
        }
        DeclarationKind::Trait { methods } => {
            let children = methods
                .iter()
                .map(|method| {
                    let m_range = line_index.offsets_to_range(text, method.range.clone());
                    let m_sel = clamp_range(
                        line_index.offsets_to_range(text, method.name_range.clone()),
                        m_range,
                    );
                    LspDocumentSymbol {
                        name: method.name.clone(),
                        kind: LspSymbolKind::Method,
                        public: false,
                        detail: None,
                        range: m_range,
                        selection_range: m_sel,
                        body_range: None,
                        children: Vec::new(),
                    }
                })
                .collect();
            (LspSymbolKind::Trait, children)
        }
        DeclarationKind::Impl { .. } => (LspSymbolKind::Impl, Vec::new()),
    };

    LspDocumentSymbol {
        name: decl.name.clone(),
        kind,
        public: decl.public,
        detail,
        range: full_range,
        selection_range,
        body_range,
        children,
    }
}

fn find_name_range(
    text: &str,
    decl: &Declaration,
    line_index: &LineIndex,
    full_range: Range,
) -> Range {
    let header_end = decl
        .body
        .as_ref()
        .map_or(decl.range.end, |b| b.start)
        .min(decl.range.end);
    let header_start = decl.range.start.min(header_end);
    find_subslice_range(
        text,
        header_start..header_end,
        &decl.name,
        line_index,
        full_range,
    )
}

fn find_subslice_range(
    text: &str,
    search_bytes: std::ops::Range<usize>,
    needle: &str,
    line_index: &LineIndex,
    fallback: Range,
) -> Range {
    if needle.is_empty() {
        return fallback;
    }
    let start = text.floor_char_boundary(search_bytes.start.min(text.len()));
    let end = text.floor_char_boundary(search_bytes.end.min(text.len())).max(start);
    let slice = &text[start..end];

    let mut offset = 0;
    while let Some(rel) = slice[offset..].find(needle) {
        let abs_start = start + offset + rel;
        let abs_end = abs_start + needle.len();
        let left_ok = abs_start == start
            || !slice[..offset + rel]
                .chars()
                .next_back()
                .is_some_and(is_ident_char);
        let right_ok = abs_end == end
            || !slice[offset + rel + needle.len()..]
                .chars()
                .next()
                .is_some_and(is_ident_char);
        if left_ok && right_ok {
            let candidate = line_index.offsets_to_range(text, abs_start..abs_end);
            return clamp_range(candidate, fallback);
        }
        offset += rel + needle.len();
    }
    fallback
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn clamp_range(inner: Range, outer: Range) -> Range {
    let start = inner.start.max(outer.start).min(outer.end);
    let end = inner.end.max(start).min(outer.end);
    Range::new(start, end)
}
