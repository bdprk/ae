//! LSP references (`textDocument/references`) and completion (`textDocument/completion`)
//! over parsed AE declarations and UTF-16 document positions.

use std::collections::BTreeMap;

use ae_syntax::declaration::Declaration;

use crate::json::JsonValue;
use crate::nav::{
    collect_nav_symbols, extract_identifier_at, is_ident_continue, is_ident_start, resolve_symbol,
};
use crate::position::{LineIndex, Position};
use crate::symbols::LspSymbolKind;

pub(crate) const AE_KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "struct", "enum", "trait", "impl", "if", "else", "while", "for", "match",
    "return", "pub", "use", "true", "false",
];

const LSP_COMPLETION_KIND_METHOD: u32 = 2;
const LSP_COMPLETION_KIND_FUNCTION: u32 = 3;
const LSP_COMPLETION_KIND_FIELD: u32 = 5;
const LSP_COMPLETION_KIND_INTERFACE: u32 = 8;
const LSP_COMPLETION_KIND_ENUM: u32 = 13;
const LSP_COMPLETION_KIND_KEYWORD: u32 = 14;
const LSP_COMPLETION_KIND_ENUM_MEMBER: u32 = 20;
const LSP_COMPLETION_KIND_STRUCT: u32 = 22;

/// Compute an LSP `Location[]` JSON array for all references to the symbol at `position`.
#[must_use]
pub fn references_at_position(
    uri: &str,
    text: &str,
    line_index: &LineIndex,
    declarations: &[Declaration],
    position: Position,
    include_declaration: bool,
) -> JsonValue {
    let Some((ident, ident_bytes, _ident_range)) =
        extract_identifier_at(text, line_index, position)
    else {
        return JsonValue::Array(Vec::new());
    };

    let symbols = collect_nav_symbols(text, line_index, declarations);
    let Some(symbol) = resolve_symbol(&symbols, text, ident, &ident_bytes) else {
        return JsonValue::Array(Vec::new());
    };

    let mut locations = Vec::new();
    for range in find_identifier_occurrences(text, ident) {
        if !include_declaration && range == symbol.selection_bytes {
            continue;
        }
        let lsp_range = line_index.offsets_to_range(text, range);
        let mut loc = BTreeMap::new();
        loc.insert("uri".to_owned(), JsonValue::String(uri.to_owned()));
        loc.insert("range".to_owned(), lsp_range.to_json());
        locations.push(JsonValue::Object(loc));
    }

    JsonValue::Array(locations)
}

/// Compute a deterministically sorted, deduplicated LSP `CompletionItem[]` JSON array
/// for the identifier prefix immediately before `position`.
#[must_use]
pub fn completion_at_position(
    text: &str,
    line_index: &LineIndex,
    declarations: &[Declaration],
    position: Position,
) -> JsonValue {
    let prefix = extract_prefix_before(text, line_index, position);
    let symbols = collect_nav_symbols(text, line_index, declarations);

    let mut items: BTreeMap<String, (u32, String)> = BTreeMap::new();
    for sym in &symbols {
        let Some((kind, detail)) = symbol_completion_meta(sym.kind, sym.parent_name.as_deref())
        else {
            continue;
        };
        if sym.name.starts_with(prefix) {
            items
                .entry(sym.name.clone())
                .or_insert_with(|| (kind, detail));
        }
    }

    for &kw in AE_KEYWORDS {
        if kw.starts_with(prefix) {
            items
                .entry(kw.to_owned())
                .or_insert_with(|| (LSP_COMPLETION_KIND_KEYWORD, "keyword".to_owned()));
        }
    }

    let json_items = items
        .into_iter()
        .map(|(label, (kind, detail))| {
            let mut obj = BTreeMap::new();
            obj.insert("label".to_owned(), JsonValue::String(label));
            obj.insert("kind".to_owned(), JsonValue::Number(f64::from(kind)));
            obj.insert("detail".to_owned(), JsonValue::String(detail));
            JsonValue::Object(obj)
        })
        .collect();

    JsonValue::Array(json_items)
}

fn extract_prefix_before<'a>(
    text: &'a str,
    line_index: &LineIndex,
    position: Position,
) -> &'a str {
    let offset = line_index.position_to_offset(text, position).min(text.len());
    let mut start = offset;
    for (idx, ch) in text[..offset].char_indices().rev() {
        if is_ident_continue(ch) {
            start = idx;
        } else {
            break;
        }
    }
    &text[start..offset]
}

fn symbol_completion_meta(kind: LspSymbolKind, parent: Option<&str>) -> Option<(u32, String)> {
    match kind {
        LspSymbolKind::Function => Some((LSP_COMPLETION_KIND_FUNCTION, "fn".to_owned())),
        LspSymbolKind::Struct => Some((LSP_COMPLETION_KIND_STRUCT, "struct".to_owned())),
        LspSymbolKind::Enum => Some((LSP_COMPLETION_KIND_ENUM, "enum".to_owned())),
        LspSymbolKind::Trait => Some((LSP_COMPLETION_KIND_INTERFACE, "trait".to_owned())),
        LspSymbolKind::Method => {
            let detail = parent.map_or_else(|| "method".to_owned(), |p| format!("method ({p})"));
            Some((LSP_COMPLETION_KIND_METHOD, detail))
        }
        LspSymbolKind::Field => {
            let detail = parent.map_or_else(|| "field".to_owned(), |p| format!("field ({p})"));
            Some((LSP_COMPLETION_KIND_FIELD, detail))
        }
        LspSymbolKind::EnumMember => {
            let detail = parent.map_or_else(|| "variant".to_owned(), |p| format!("variant ({p})"));
            Some((LSP_COMPLETION_KIND_ENUM_MEMBER, detail))
        }
        LspSymbolKind::Impl => None,
    }
}

pub(crate) fn find_identifier_occurrences(text: &str, target: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }

        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        if is_ident_start(ch) {
            let start = i;
            i += ch.len_utf8();
            while i < bytes.len() {
                let Some(next) = text[i..].chars().next() else {
                    break;
                };
                if is_ident_continue(next) {
                    i += next.len_utf8();
                } else {
                    break;
                }
            }
            if &text[start..i] == target {
                out.push(start..i);
            }
        } else {
            i += ch.len_utf8();
        }
    }

    out
}
