//! Incremental LSP document session backed by [`ae_query::QueryDb`].

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use ae_query::{CheckSummary, FileId, Fingerprint, QueryDb, QueryKey, QueryKind, QueryStats};

use crate::actions::{code_actions_for_document, signature_help_at_position};
use crate::complete::{completion_at_position, references_at_position};
use crate::json::JsonValue;
use crate::lifecycle::{formatting_edits_json, initialize_result_json};
use crate::nav::{definition_at_position, hover_at_position};
use crate::position::{LineIndex, Position};
use crate::refactor::{prepare_rename_json, rename_json, workspace_symbols_json};
use crate::session_types::{
    check_cancel, convert_diagnostics, dispatch_session_result, extract_include_declaration,
    extract_new_name, extract_workspace_query, json_rpc_error, validate_position_request,
    validate_uri_request,
};
pub use crate::session_types::{
    CancelToken, LspDiagnostic, SessionError, TextDocumentContentChangeEvent,
};
use crate::symbols::{extract_document_symbols, symbols_to_lsp_json};
pub use crate::symbols::{LspDocumentSymbol, LspSymbolKind};

#[derive(Debug, Clone)]
struct DocumentState {
    file_id: FileId,
    version: i64,
    text: String,
    line_index: LineIndex,
    last_interface_fingerprint: Option<Fingerprint>,
}

/// A diagnostics source injected by the host application: given the full
/// document text, it returns the diagnostics to publish. The CLI wires this
/// to the `ae-compiler` front end so editor diagnostics carry compiler codes
/// and full spans instead of parse-level output only.
pub type DiagnosticsProvider = Arc<dyn Fn(&str) -> Vec<LspDiagnostic>>;

/// Stateful LSP session managing open documents and incremental queries over [`QueryDb`].
#[derive(Clone, Default)]
pub struct LspSession {
    db: QueryDb,
    next_file_id: u32,
    uri_to_file: BTreeMap<String, FileId>,
    documents: BTreeMap<String, DocumentState>,
    diagnostics_provider: Option<DiagnosticsProvider>,
}

impl fmt::Debug for LspSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LspSession")
            .field("next_file_id", &self.next_file_id)
            .field("uri_to_file", &self.uri_to_file)
            .field("documents", &self.documents)
            .field(
                "diagnostics_provider",
                &self.diagnostics_provider.as_ref().map(|_| "<provider>"),
            )
            .finish_non_exhaustive()
    }
}

impl LspSession {
    /// Create an empty [`LspSession`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Borrow the underlying [`QueryDb`].
    #[must_use]
    pub fn db(&self) -> &QueryDb {
        &self.db
    }

    /// Mutably borrow the underlying [`QueryDb`].
    pub fn db_mut(&mut self) -> &mut QueryDb {
        &mut self.db
    }

    /// Open (or re-open) a document in the session and register its source in [`QueryDb`].
    pub fn did_open(
        &mut self,
        uri: impl Into<String>,
        version: i64,
        text: impl Into<String>,
    ) -> FileId {
        let uri = uri.into();
        let text = text.into();
        let file_id = if let Some(&existing) = self.uri_to_file.get(&uri) {
            existing
        } else {
            let id = FileId(self.next_file_id);
            self.next_file_id = self.next_file_id.saturating_add(1);
            self.uri_to_file.insert(uri.clone(), id);
            id
        };

        let line_index = LineIndex::new(&text);
        self.db.set_source(file_id, uri.clone(), text.clone());
        self.documents.insert(
            uri,
            DocumentState {
                file_id,
                version,
                text,
                line_index,
                last_interface_fingerprint: None,
            },
        );
        file_id
    }

    /// Apply a sequence of full or incremental UTF-16 range changes to an open document.
    pub fn did_change(
        &mut self,
        uri: &str,
        version: i64,
        changes: &[TextDocumentContentChangeEvent],
    ) -> Result<(), SessionError> {
        let Some(doc) = self.documents.get_mut(uri) else {
            return Err(SessionError::UnknownDocument(uri.to_owned()));
        };

        if changes.is_empty() {
            doc.version = version;
            return Ok(());
        }

        for change in changes {
            match change.range {
                None => {
                    doc.text.clone_from(&change.text);
                }
                Some(range) => {
                    let byte_range = doc.line_index.range_to_offsets(&doc.text, range);
                    doc.text.replace_range(byte_range, &change.text);
                }
            }
            doc.line_index = LineIndex::new(&doc.text);
        }

        doc.version = version;
        doc.last_interface_fingerprint = None;
        let file_id = doc.file_id;
        let updated_text = doc.text.clone();
        self.db.set_source(file_id, uri, updated_text);
        Ok(())
    }

    /// Close an open document. Returns `true` if the document was open.
    pub fn did_close(&mut self, uri: &str) -> bool {
        let Some(doc) = self.documents.remove(uri) else { return false };
        self.db.remove_source(doc.file_id);
        true
    }

    /// Register a directed import edge from `importer_uri` to `imported_uri`.
    pub fn register_import(
        &mut self,
        importer_uri: &str,
        imported_uri: &str,
    ) -> Result<(), SessionError> {
        let importer = self
            .uri_to_file
            .get(importer_uri)
            .copied()
            .ok_or_else(|| SessionError::UnknownDocument(importer_uri.to_owned()))?;
        let imported = self
            .uri_to_file
            .get(imported_uri)
            .copied()
            .ok_or_else(|| SessionError::UnknownDocument(imported_uri.to_owned()))?;
        self.db.register_import(importer, imported);
        Ok(())
    }

    /// Install (or clear) the diagnostics provider whose output replaces the
    /// parse-level diagnostics published by [`LspSession::diagnostics`].
    pub fn set_diagnostics_provider(&mut self, provider: Option<DiagnosticsProvider>) {
        self.diagnostics_provider = provider;
    }

    /// Return `true` if `uri` is currently open.
    #[must_use]
    pub fn is_open(&self, uri: &str) -> bool {
        self.documents.contains_key(uri)
    }

    /// Return the current text of an open document.
    #[must_use]
    pub fn document_text(&self, uri: &str) -> Option<&str> {
        self.documents.get(uri).map(|d| d.text.as_str())
    }

    /// Return the current version of an open document.
    #[must_use]
    pub fn document_version(&self, uri: &str) -> Option<i64> {
        self.documents.get(uri).map(|d| d.version)
    }

    /// Return the [`FileId`] assigned to `uri`, if known.
    #[must_use]
    pub fn file_id(&self, uri: &str) -> Option<FileId> {
        self.uri_to_file.get(uri).copied()
    }

    /// Return the last computed public-interface [`Fingerprint`] for an open document.
    #[must_use]
    pub fn last_interface_fingerprint(&self, uri: &str) -> Option<Fingerprint> {
        self.documents
            .get(uri)
            .and_then(|d| d.last_interface_fingerprint)
    }

    /// Return aggregate [`QueryStats`] from the underlying [`QueryDb`].
    #[must_use]
    pub fn query_stats(&self) -> QueryStats {
        self.db.stats()
    }

    /// Return how many times `kind` has been recomputed for `uri`, if known.
    #[must_use]
    pub fn recompute_count(&self, uri: &str, kind: QueryKind) -> Option<u64> {
        self.uri_to_file
            .get(uri)
            .copied()
            .map(|file| self.db.recompute_count(QueryKey { kind, file }))
    }

    /// Compute LSP diagnostics for `uri`, respecting `cancel` and leveraging [`QueryDb`].
    pub fn diagnostics(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<Vec<LspDiagnostic>, SessionError> {
        check_cancel(cancel)?;

        let (file_id, text, line_index) = {
            let doc = self
                .documents
                .get(uri)
                .ok_or_else(|| SessionError::UnknownDocument(uri.to_owned()))?;
            (doc.file_id, doc.text.clone(), doc.line_index.clone())
        };

        check_cancel(cancel)?;
        let parsed = self.db.parse_file(file_id)?;

        check_cancel(cancel)?;
        let _checked = self.db.check_file(file_id)?;

        check_cancel(cancel)?;
        let iface_fp = self.db.public_interface_fingerprint(file_id)?;
        if let Some(doc) = self.documents.get_mut(uri) {
            doc.last_interface_fingerprint = Some(iface_fp);
        }

        check_cancel(cancel)?;
        // A host-injected provider (the CLI bridges `ae-compiler`'s front end)
        // owns the published diagnostics; without one, fall back to the
        // parse-level output from `ae-query`.
        if let Some(provider) = &self.diagnostics_provider {
            return Ok(provider(&text));
        }
        Ok(convert_diagnostics(&text, &line_index, parsed))
    }

    /// Compute top-level document symbols for `uri` using incremental `parse_file`.
    pub fn document_symbols(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<Vec<LspDocumentSymbol>, SessionError> {
        let (text, line_index, parsed) = self.parse_open_document(uri, cancel)?;
        Ok(extract_document_symbols(
            &text,
            &line_index,
            &parsed.declarations,
        ))
    }

    /// Compute LSP `DocumentSymbol[]` JSON for `uri` (`textDocument/documentSymbol` result).
    pub fn document_symbols_json(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        let symbols = self.document_symbols(uri, cancel)?;
        Ok(symbols_to_lsp_json(&symbols))
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/documentSymbol` request and return a JSON-RPC response.
    pub fn handle_document_symbol_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_uri_request(
            request,
            "textDocument/documentSymbol",
            cancel,
            Self::document_symbols_json,
        )
    }

    /// Compute LSP `Hover` JSON for `uri` at UTF-16 `position`, or `JsonValue::Null`.
    pub fn hover_json(
        &mut self,
        uri: &str,
        position: Position,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        let (text, line_index, parsed) = self.parse_open_document(uri, cancel)?;
        Ok(hover_at_position(
            &text,
            &line_index,
            &parsed.declarations,
            position,
        ))
    }

    /// Compute LSP `Location` JSON for `uri` at UTF-16 `position`, or `JsonValue::Null`.
    pub fn definition_json(
        &mut self,
        uri: &str,
        position: Position,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        let (text, line_index, parsed) = self.parse_open_document(uri, cancel)?;
        Ok(definition_at_position(
            uri,
            &text,
            &line_index,
            &parsed.declarations,
            position,
        ))
    }

    /// Compute LSP `Location[]` JSON for all references to the symbol at `position`.
    pub fn references_json(
        &mut self,
        uri: &str,
        position: Position,
        include_declaration: bool,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        let (text, line_index, parsed) = self.parse_open_document(uri, cancel)?;
        Ok(references_at_position(
            uri,
            &text,
            &line_index,
            &parsed.declarations,
            position,
            include_declaration,
        ))
    }

    /// Compute LSP `CompletionItem[]` JSON for the identifier prefix before `position`.
    pub fn completion_json(
        &mut self,
        uri: &str,
        position: Position,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        let (text, line_index, parsed) = self.parse_open_document(uri, cancel)?;
        Ok(completion_at_position(
            &text,
            &line_index,
            &parsed.declarations,
            position,
        ))
    }

    /// Compute LSP `Range` JSON for `textDocument/prepareRename`, or `JsonValue::Null`.
    pub fn prepare_rename_json(
        &mut self,
        uri: &str,
        position: Position,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        let (text, line_index, _parsed) = self.parse_open_document(uri, cancel)?;
        Ok(prepare_rename_json(&text, &line_index, position))
    }

    /// Compute LSP `WorkspaceEdit` JSON for `textDocument/rename`, or `JsonValue::Null`.
    pub fn rename_json(
        &mut self,
        uri: &str,
        position: Position,
        new_name: &str,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        let (text, line_index, _parsed) = self.parse_open_document(uri, cancel)?;
        rename_json(uri, &text, &line_index, position, new_name).map_err(SessionError::InvalidParams)
    }

    /// Search all open documents for symbols matching `query` (`workspace/symbol`).
    pub fn workspace_symbols_json(
        &mut self,
        query: &str,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        check_cancel(cancel)?;
        let open_docs: Vec<(String, FileId, String, LineIndex)> = self
            .documents
            .iter()
            .map(|(uri, doc)| (uri.clone(), doc.file_id, doc.text.clone(), doc.line_index.clone()))
            .collect();

        let mut per_doc = Vec::with_capacity(open_docs.len());
        for (uri, file_id, text, line_index) in open_docs {
            check_cancel(cancel)?;
            let parsed = self.db.parse_file(file_id)?;
            check_cancel(cancel)?;
            let symbols = extract_document_symbols(&text, &line_index, &parsed.declarations);
            per_doc.push((uri, symbols));
        }

        let refs = per_doc
            .iter()
            .map(|(uri, symbols)| (uri.as_str(), symbols.as_slice()));
        Ok(workspace_symbols_json(refs, query))
    }

}

mod requests;
