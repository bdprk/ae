//! LSP lifecycle (`initialize`, `shutdown`) and document formatting helpers.

use std::collections::BTreeMap;

use crate::json::JsonValue;
use crate::position::LineIndex;

/// Build the LSP `InitializeResult` JSON payload for `ae-lsp`.
#[must_use]
pub fn initialize_result_json() -> JsonValue {
    let mut sync_opts = BTreeMap::new();
    sync_opts.insert("openClose".to_owned(), JsonValue::Bool(true));
    sync_opts.insert("change".to_owned(), JsonValue::Number(2.0));

    let mut rename_opts = BTreeMap::new();
    rename_opts.insert("prepareProvider".to_owned(), JsonValue::Bool(true));

    let mut sig_help_opts = BTreeMap::new();
    sig_help_opts.insert(
        "triggerCharacters".to_owned(),
        JsonValue::Array(vec![
            JsonValue::String("(".to_owned()),
            JsonValue::String(",".to_owned()),
        ]),
    );

    let mut capabilities = BTreeMap::new();
    capabilities.insert("textDocumentSync".to_owned(), JsonValue::Object(sync_opts));
    capabilities.insert("documentSymbolProvider".to_owned(), JsonValue::Bool(true));
    capabilities.insert("hoverProvider".to_owned(), JsonValue::Bool(true));
    capabilities.insert("definitionProvider".to_owned(), JsonValue::Bool(true));
    capabilities.insert("referencesProvider".to_owned(), JsonValue::Bool(true));
    capabilities.insert(
        "completionProvider".to_owned(),
        JsonValue::Object(BTreeMap::new()),
    );
    capabilities.insert(
        "signatureHelpProvider".to_owned(),
        JsonValue::Object(sig_help_opts),
    );
    capabilities.insert("codeActionProvider".to_owned(), JsonValue::Bool(true));
    capabilities.insert("renameProvider".to_owned(), JsonValue::Object(rename_opts));
    capabilities.insert("workspaceSymbolProvider".to_owned(), JsonValue::Bool(true));
    capabilities.insert(
        "documentFormattingProvider".to_owned(),
        JsonValue::Bool(true),
    );

    let mut server_info = BTreeMap::new();
    server_info.insert("name".to_owned(), JsonValue::String("ae-lsp".to_owned()));
    server_info.insert(
        "version".to_owned(),
        JsonValue::String(env!("CARGO_PKG_VERSION").to_owned()),
    );

    let mut result = BTreeMap::new();
    result.insert("capabilities".to_owned(), JsonValue::Object(capabilities));
    result.insert("serverInfo".to_owned(), JsonValue::Object(server_info));
    JsonValue::Object(result)
}

/// Normalize line endings (`\n`), strip trailing line whitespace, and ensure a
/// single final trailing newline for non-empty documents.
#[must_use]
pub fn format_document_text(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<&str> = normalized.split('\n').map(str::trim_end).collect();
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        return String::new();
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Compute LSP `TextEdit[]` JSON for `textDocument/formatting`.
///
/// Returns `[]` when `text` is already clean, or a single whole-document
/// `TextEdit` using accurate UTF-16 end coordinates.
#[must_use]
pub fn formatting_edits_json(text: &str, line_index: &LineIndex) -> JsonValue {
    let formatted = format_document_text(text);
    if formatted == text {
        return JsonValue::Array(Vec::new());
    }

    let range = line_index.offsets_to_range(text, 0..text.len());
    let mut edit = BTreeMap::new();
    edit.insert("range".to_owned(), range.to_json());
    edit.insert("newText".to_owned(), JsonValue::String(formatted));
    JsonValue::Array(vec![JsonValue::Object(edit)])
}
