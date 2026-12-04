//! Incremental LSP document session backed by [`ae_query::QueryDb`].

use std::collections::BTreeMap;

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

/// Stateful LSP session managing open documents and incremental queries over [`QueryDb`].
#[derive(Debug, Clone, Default)]
pub struct LspSession {
    db: QueryDb,
    next_file_id: u32,
    uri_to_file: BTreeMap<String, FileId>,
    documents: BTreeMap<String, DocumentState>,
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
        self.documents.remove(uri).is_some()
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

    /// Dispatch a JSON-RPC 2.0 `textDocument/hover` request and return a JSON-RPC response.
    pub fn handle_hover_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_position_request(request, "textDocument/hover", cancel, Self::hover_json)
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/definition` request and return a JSON-RPC response.
    pub fn handle_definition_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_position_request(
            request,
            "textDocument/definition",
            cancel,
            Self::definition_json,
        )
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/references` request and return a JSON-RPC response.
    pub fn handle_references_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let (id, uri, position) =
            match validate_position_request(request, "textDocument/references") {
                Ok(parts) => parts,
                Err(err_resp) => return err_resp,
            };
        let include_declaration = extract_include_declaration(request);
        let result = self.references_json(uri, position, include_declaration, cancel);
        dispatch_session_result(id, result)
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/completion` request and return a JSON-RPC response.
    pub fn handle_completion_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_position_request(
            request,
            "textDocument/completion",
            cancel,
            Self::completion_json,
        )
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/prepareRename` request and return a JSON-RPC response.
    pub fn handle_prepare_rename_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_position_request(
            request,
            "textDocument/prepareRename",
            cancel,
            Self::prepare_rename_json,
        )
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/rename` request and return a JSON-RPC response.
    pub fn handle_rename_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let (id, uri, position) = match validate_position_request(request, "textDocument/rename") {
            Ok(parts) => parts,
            Err(err_resp) => return err_resp,
        };
        let Some(new_name) = extract_new_name(request) else {
            return json_rpc_error(id, -32602, "missing or invalid params.newName");
        };
        let result = self.rename_json(uri, position, new_name, cancel);
        dispatch_session_result(id, result)
    }

    /// Dispatch a JSON-RPC 2.0 `workspace/symbol` request and return a JSON-RPC response.
    pub fn handle_workspace_symbol_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let id = request.get("id").cloned().unwrap_or(JsonValue::Null);
        let Some(method) = request.get("method").and_then(JsonValue::as_str) else {
            return json_rpc_error(id, -32600, "missing JSON-RPC method");
        };
        if method != "workspace/symbol" {
            return json_rpc_error(id, -32601, format!("method not found: {method}"));
        }
        let query = match extract_workspace_query(request) {
            Ok(q) => q,
            Err(msg) => return json_rpc_error(id, -32602, msg),
        };
        let result = self.workspace_symbols_json(query, cancel);
        dispatch_session_result(id, result)
    }

    /// Compute LSP `SignatureHelp` JSON for `uri` at UTF-16 `position`, or `JsonValue::Null`.
    pub fn signature_help_json(
        &mut self,
        uri: &str,
        position: Position,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        let (text, line_index, parsed) = self.parse_open_document(uri, cancel)?;
        Ok(signature_help_at_position(
            &text,
            &line_index,
            &parsed.declarations,
            position,
        ))
    }

    /// Compute LSP `CodeAction[]` JSON for `uri`.
    pub fn code_action_json(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        check_cancel(cancel)?;
        let doc = self
            .documents
            .get(uri)
            .ok_or_else(|| SessionError::UnknownDocument(uri.to_owned()))?;
        Ok(code_actions_for_document(uri, &doc.text, &doc.line_index))
    }

    /// Compute LSP `TextEdit[]` JSON for `textDocument/formatting`.
    pub fn formatting_json(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        check_cancel(cancel)?;
        let doc = self
            .documents
            .get(uri)
            .ok_or_else(|| SessionError::UnknownDocument(uri.to_owned()))?;
        Ok(formatting_edits_json(&doc.text, &doc.line_index))
    }

    /// Dispatch a JSON-RPC 2.0 `initialize` request and return a JSON-RPC response.
    pub fn handle_initialize_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let id = request.get("id").cloned().unwrap_or(JsonValue::Null);
        let result = check_cancel(cancel).map(|()| initialize_result_json());
        dispatch_session_result(id, result)
    }

    /// Dispatch a JSON-RPC 2.0 `shutdown` request and return a JSON-RPC response.
    pub fn handle_shutdown_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let id = request.get("id").cloned().unwrap_or(JsonValue::Null);
        let result = check_cancel(cancel).map(|()| JsonValue::Null);
        dispatch_session_result(id, result)
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/signatureHelp` request and return a JSON-RPC response.
    pub fn handle_signature_help_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_position_request(
            request,
            "textDocument/signatureHelp",
            cancel,
            Self::signature_help_json,
        )
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/codeAction` request and return a JSON-RPC response.
    pub fn handle_code_action_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_uri_request(
            request,
            "textDocument/codeAction",
            cancel,
            Self::code_action_json,
        )
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/formatting` request and return a JSON-RPC response.
    pub fn handle_formatting_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_uri_request(
            request,
            "textDocument/formatting",
            cancel,
            Self::formatting_json,
        )
    }

    fn dispatch_uri_request(
        &mut self,
        request: &JsonValue,
        expected_method: &str,
        cancel: &CancelToken,
        f: fn(&mut Self, &str, &CancelToken) -> Result<JsonValue, SessionError>,
    ) -> JsonValue {
        let (id, uri) = match validate_uri_request(request, expected_method) {
            Ok(parts) => parts,
            Err(err_resp) => return err_resp,
        };
        let result = f(self, uri, cancel);
        dispatch_session_result(id, result)
    }

    fn dispatch_position_request(
        &mut self,
        request: &JsonValue,
        expected_method: &str,
        cancel: &CancelToken,
        f: fn(&mut Self, &str, Position, &CancelToken) -> Result<JsonValue, SessionError>,
    ) -> JsonValue {
        let (id, uri, position) = match validate_position_request(request, expected_method) {
            Ok(parts) => parts,
            Err(err_resp) => return err_resp,
        };
        let result = f(self, uri, position, cancel);
        dispatch_session_result(id, result)
    }

    /// Unified JSON-RPC 2.0 request router for supported LSP methods.
    pub fn handle_request(&mut self, request: &JsonValue, cancel: &CancelToken) -> JsonValue {
        let id = request.get("id").cloned().unwrap_or(JsonValue::Null);
        let Some(method) = request.get("method").and_then(JsonValue::as_str) else {
            return json_rpc_error(id, -32600, "missing JSON-RPC method");
        };
        match method {
            "initialize" => self.handle_initialize_request(request, cancel),
            "shutdown" => self.handle_shutdown_request(request, cancel),
            "textDocument/documentSymbol" => self.handle_document_symbol_request(request, cancel),
            "textDocument/hover" => self.handle_hover_request(request, cancel),
            "textDocument/definition" => self.handle_definition_request(request, cancel),
            "textDocument/references" => self.handle_references_request(request, cancel),
            "textDocument/completion" => self.handle_completion_request(request, cancel),
            "textDocument/signatureHelp" => self.handle_signature_help_request(request, cancel),
            "textDocument/codeAction" => self.handle_code_action_request(request, cancel),
            "textDocument/prepareRename" => self.handle_prepare_rename_request(request, cancel),
            "textDocument/rename" => self.handle_rename_request(request, cancel),
            "textDocument/formatting" => self.handle_formatting_request(request, cancel),
            "workspace/symbol" => self.handle_workspace_symbol_request(request, cancel),
            _ => json_rpc_error(id, -32601, format!("method not found: {method}")),
        }
    }

    fn parse_open_document(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<(String, LineIndex, ae_query::ParseSummary), SessionError> {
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
        Ok((text, line_index, parsed))
    }

    /// Compute and record the public-interface [`Fingerprint`] for `uri`.
    pub fn interface_fingerprint(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<Fingerprint, SessionError> {
        check_cancel(cancel)?;

        let file_id = self
            .documents
            .get(uri)
            .map(|d| d.file_id)
            .ok_or_else(|| SessionError::UnknownDocument(uri.to_owned()))?;

        check_cancel(cancel)?;
        let fp = self.db.public_interface_fingerprint(file_id)?;

        check_cancel(cancel)?;
        if let Some(doc) = self.documents.get_mut(uri) {
            doc.last_interface_fingerprint = Some(fp);
        }

        Ok(fp)
    }

    /// Run [`QueryDb::check_file`] for `uri`, respecting `cancel` and early cutoff.
    pub fn check_with_cancel(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<CheckSummary, SessionError> {
        check_cancel(cancel)?;

        let file_id = self
            .documents
            .get(uri)
            .map(|d| d.file_id)
            .ok_or_else(|| SessionError::UnknownDocument(uri.to_owned()))?;

        check_cancel(cancel)?;
        let summary = self.db.check_file(file_id)?;

        check_cancel(cancel)?;
        Ok(summary)
    }
}
