//! Diagnostics: checking document text, publishing the LSP notification,
//! and the quick-fix actions built from diagnostic suggestions.

use std::collections::BTreeMap;

use super::{Diagnostic, JsonValue, LineIndex, LspServer, Range};

impl LspServer {
    pub fn check_text(&self, text: &str) -> Vec<Diagnostic> {
        let Err(diagnostic) = crate::frontend::check_source_diagnostic(text) else {
            return Vec::new();
        };
        let index = LineIndex::new(text);
        let offsets = diagnostic.primary.map_or(0..0, |label| label.span.range);
        let start = index.offset_to_position(text, offsets.start);
        let end = index.offset_to_position(text, offsets.end);
        vec![Diagnostic {
            range: Range { start, end },
            severity: 1,
            code: diagnostic.code,
            message: diagnostic.message,
        }]
    }

    pub fn publish_diagnostics(&self, uri: &str) -> String {
        let diags = self
            .documents
            .get(uri)
            .map(|doc| self.check_text(&doc.text))
            .unwrap_or_default();

        let diag_arr = diags
            .into_iter()
            .map(|d| {
                let mut m = BTreeMap::new();
                m.insert("range".to_owned(), Self::range_to_json(&d.range));
                m.insert("severity".to_owned(), JsonValue::Number(d.severity as f64));
                if let Some(code) = d.code {
                    m.insert("code".to_owned(), JsonValue::String(code));
                }
                m.insert("message".to_owned(), JsonValue::String(d.message));
                JsonValue::Object(m)
            })
            .collect::<Vec<_>>();

        let mut params = BTreeMap::new();
        params.insert("uri".to_owned(), JsonValue::String(uri.to_owned()));
        params.insert("diagnostics".to_owned(), JsonValue::Array(diag_arr));
        if let Some(doc) = self.documents.get(uri) {
            params.insert("version".to_owned(), JsonValue::Number(doc.version as f64));
        }

        let mut notif = BTreeMap::new();
        notif.insert("jsonrpc".to_owned(), JsonValue::String("2.0".to_owned()));
        notif.insert("method".to_owned(), JsonValue::String("textDocument/publishDiagnostics".to_owned()));
        notif.insert("params".to_owned(), JsonValue::Object(params));
        JsonValue::Object(notif).serialize()
    }

    /// R3d: quick fixes — each diagnostic suggestion becomes a quickfix
/// action titled with the suggestion text and carrying the diagnostic it
/// addresses.
    pub(super) fn quick_fixes(&self, uri: &str) -> Vec<(String, Diagnostic)> {
        let Some(doc) = self.documents.get(uri) else {
            return Vec::new();
        };
        let Err(diagnostic) = crate::frontend::check_source_diagnostic(&doc.text) else {
            return Vec::new();
        };
        let index = LineIndex::new(&doc.text);
        let offsets = diagnostic.primary.map_or(0..0, |label| label.span.range);
        let start = index.offset_to_position(&doc.text, offsets.start);
        let end = index.offset_to_position(&doc.text, offsets.end);
        let located = Diagnostic {
            range: Range { start, end },
            severity: 1,
            code: diagnostic.code.clone(),
            message: diagnostic.message.clone(),
        };
        diagnostic.suggestions.iter()
            .map(|suggestion| (suggestion.clone(), located.clone()))
            .collect()
    }
}
