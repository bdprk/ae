//! LSP rename (`textDocument/prepareRename`, `textDocument/rename`) and
//! workspace symbol (`workspace/symbol`) helpers.

use std::collections::BTreeMap;

use crate::complete::{AE_KEYWORDS, find_identifier_occurrences};
use crate::json::JsonValue;
use crate::nav::{extract_identifier_at, is_ident_continue, is_ident_start};
use crate::position::{LineIndex, Position, Range};
use crate::symbols::LspDocumentSymbol;

/// Return `true` if `name` is a valid, non-keyword AE identifier.
#[must_use]
pub fn is_valid_identifier_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    is_ident_start(first) && chars.all(is_ident_continue) && !is_ae_keyword(name)
}

fn is_ae_keyword(ident: &str) -> bool {
    AE_KEYWORDS.contains(&ident)
}

/// Compute the LSP `Range` JSON for `textDocument/prepareRename`, or `JsonValue::Null`
/// if `position` is not on a renameable identifier.
#[must_use]
pub fn prepare_rename_json(text: &str, line_index: &LineIndex, position: Position) -> JsonValue {
    let Some((ident, ident_bytes, ident_range)) = extract_identifier_at(text, line_index, position)
    else {
        return JsonValue::Null;
    };
    if is_ae_keyword(ident) {
        return JsonValue::Null;
    }
    if !find_identifier_occurrences(text, ident).contains(&ident_bytes) {
        return JsonValue::Null;
    }
    ident_range.to_json()
}

/// Compute an LSP `WorkspaceEdit` JSON for `textDocument/rename`, or `JsonValue::Null`
/// if `position` is not on a renameable identifier.
///
/// # Errors
///
/// Returns `Err` if `new_name` is not a valid non-keyword AE identifier.
pub fn rename_json(
    uri: &str,
    text: &str,
    line_index: &LineIndex,
    position: Position,
    new_name: &str,
) -> Result<JsonValue, String> {
    if !is_valid_identifier_name(new_name) {
        return Err(format!("invalid identifier for rename: {new_name:?}"));
    }

    let Some((ident, ident_bytes, _ident_range)) =
        extract_identifier_at(text, line_index, position)
    else {
        return Ok(JsonValue::Null);
    };
    if is_ae_keyword(ident) {
        return Ok(JsonValue::Null);
    }

    let occurrences = find_identifier_occurrences(text, ident);
    if !occurrences.contains(&ident_bytes) {
        return Ok(JsonValue::Null);
    }

    let edits = occurrences
        .into_iter()
        .map(|range| {
            let lsp_range = line_index.offsets_to_range(text, range);
            let mut edit = BTreeMap::new();
            edit.insert("range".to_owned(), lsp_range.to_json());
            edit.insert(
                "newText".to_owned(),
                JsonValue::String(new_name.to_owned()),
            );
            JsonValue::Object(edit)
        })
        .collect();

    let mut changes = BTreeMap::new();
    changes.insert(uri.to_owned(), JsonValue::Array(edits));

    let mut workspace_edit = BTreeMap::new();
    workspace_edit.insert("changes".to_owned(), JsonValue::Object(changes));
    Ok(JsonValue::Object(workspace_edit))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkspaceSymbolEntry {
    name: String,
    kind: u32,
    uri: String,
    range: Range,
}

/// Search `documents` for symbols matching `query` (case-insensitive substring;
/// empty query returns all symbols) and return a deterministically sorted LSP
/// `SymbolInformation[]` JSON array.
#[must_use]
pub fn workspace_symbols_json<'a, I>(documents: I, query: &str) -> JsonValue
where
    I: IntoIterator<Item = (&'a str, &'a [LspDocumentSymbol])>,
{
    let needle = query.to_lowercase();
    let mut entries = Vec::new();

    for (uri, symbols) in documents {
        collect_matching_symbols(uri, symbols, &needle, &mut entries);
    }

    entries.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.uri.cmp(&b.uri))
            .then_with(|| a.range.start.cmp(&b.range.start))
            .then_with(|| a.range.end.cmp(&b.range.end))
            .then_with(|| a.kind.cmp(&b.kind))
    });

    let json_items = entries
        .into_iter()
        .map(|entry| {
            let mut location = BTreeMap::new();
            location.insert("uri".to_owned(), JsonValue::String(entry.uri));
            location.insert("range".to_owned(), entry.range.to_json());

            let mut obj = BTreeMap::new();
            obj.insert("name".to_owned(), JsonValue::String(entry.name));
            obj.insert("kind".to_owned(), JsonValue::Number(f64::from(entry.kind)));
            obj.insert("location".to_owned(), JsonValue::Object(location));
            JsonValue::Object(obj)
        })
        .collect();

    JsonValue::Array(json_items)
}

fn collect_matching_symbols(
    uri: &str,
    symbols: &[LspDocumentSymbol],
    needle: &str,
    out: &mut Vec<WorkspaceSymbolEntry>,
) {
    for sym in symbols {
        if needle.is_empty() || sym.name.to_lowercase().contains(needle) {
            out.push(WorkspaceSymbolEntry {
                name: sym.name.clone(),
                kind: sym.kind.to_lsp_kind(),
                uri: uri.to_owned(),
                range: sym.selection_range,
            });
        }
        if !sym.children.is_empty() {
            collect_matching_symbols(uri, &sym.children, needle, out);
        }
    }
}
