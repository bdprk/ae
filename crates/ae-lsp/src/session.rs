//! Incremental LSP document session backed by [`ae_query::QueryDb`].

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ae_query::{CheckSummary, FileId, Fingerprint, QueryDb, QueryError, QueryKey, QueryKind, QueryStats};

use crate::complete::{completion_at_position, references_at_position};
use crate::json::JsonValue;
use crate::nav::{definition_at_position, hover_at_position};
use crate::position::{LineIndex, Position, Range};
use crate::symbols::{extract_document_symbols, symbols_to_lsp_json};
pub use crate::symbols::{LspDocumentSymbol, LspSymbolKind};

/// Cooperative cancellation token checked before and during LSP queries.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    /// Create a new uncancelled [`CancelToken`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Signal cancellation to any query observing this token.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Return `true` if cancellation has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Errors returned by [`LspSession`] operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    /// The operation was aborted because its [`CancelToken`] was cancelled.
    Cancelled,
    /// The requested document URI is not currently open in the session.
    UnknownDocument(String),
    /// An underlying [`QueryDb`] error occurred.
    Query(QueryError),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("LSP request cancelled"),
            Self::UnknownDocument(uri) => write!(f, "unknown LSP document: {uri}"),
            Self::Query(err) => write!(f, "query error: {err}"),
        }
    }
}

impl std::error::Error for SessionError {}

impl From<QueryError> for SessionError {
    fn from(err: QueryError) -> Self {
        Self::Query(err)
    }
}

/// Incremental or full-document change event matching LSP `TextDocumentContentChangeEvent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextDocumentContentChangeEvent {
    /// When `Some`, replaces the given UTF-16 range; when `None`, replaces the entire document.
    pub range: Option<Range>,
    pub text: String,
}

impl TextDocumentContentChangeEvent {
    /// Construct a full-document replacement event.
    #[must_use]
    pub fn full(text: impl Into<String>) -> Self {
        Self {
            range: None,
            text: text.into(),
        }
    }

    /// Construct an incremental UTF-16 range replacement event.
    #[must_use]
    pub fn incremental(range: Range, text: impl Into<String>) -> Self {
        Self {
            range: Some(range),
            text: text.into(),
        }
    }
}

/// LSP diagnostic with UTF-16 [`Range`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspDiagnostic {
    pub range: Range,
    pub severity: u32,
    pub code: Option<String>,
    pub message: String,
}

impl LspDiagnostic {
    /// Serialize this diagnostic into an LSP JSON object.
    #[must_use]
    pub fn to_json(&self) -> JsonValue {
        let mut obj = BTreeMap::new();
        obj.insert("range".to_owned(), self.range.to_json());
        obj.insert("severity".to_owned(), JsonValue::Number(f64::from(self.severity)));
        if let Some(code) = &self.code {
            obj.insert("code".to_owned(), JsonValue::String(code.clone()));
        }
        obj.insert("message".to_owned(), JsonValue::String(self.message.clone()));
        JsonValue::Object(obj)
    }
}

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
        let diagnostics = parsed
            .diagnostics
            .into_iter()
            .map(|diag| {
                let range = diag.primary.as_ref().map_or_else(
                    || Range::new(Position::new(0, 0), Position::new(0, 0)),
                    |label| line_index.offsets_to_range(&text, label.span.range.clone()),
                );
                LspDiagnostic {
                    range,
                    severity: 1,
                    code: diag.code,
                    message: diag.message,
                }
            })
            .collect();

        Ok(diagnostics)
    }

    /// Compute top-level document symbols for `uri` using incremental `parse_file`.
    pub fn document_symbols(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<Vec<LspDocumentSymbol>, SessionError> {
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
        let id = request.get("id").cloned().unwrap_or(JsonValue::Null);
        let Some(method) = request.get("method").and_then(JsonValue::as_str) else {
            return json_rpc_error(id, -32600, "missing JSON-RPC method");
        };
        if method != "textDocument/documentSymbol" {
            return json_rpc_error(id, -32601, format!("method not found: {method}"));
        }
        let Some(uri) = extract_text_document_uri(request) else {
            return json_rpc_error(id, -32602, "missing params.textDocument.uri");
        };

        let result = self.document_symbols_json(uri, cancel);
        dispatch_session_result(id, result)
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

    /// Dispatch a JSON-RPC 2.0 `textDocument/hover` request and return a JSON-RPC response.
    pub fn handle_hover_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let (id, uri, position) = match validate_position_request(request, "textDocument/hover") {
            Ok(parts) => parts,
            Err(err_resp) => return err_resp,
        };
        let result = self.hover_json(uri, position, cancel);
        dispatch_session_result(id, result)
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/definition` request and return a JSON-RPC response.
    pub fn handle_definition_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let (id, uri, position) =
            match validate_position_request(request, "textDocument/definition") {
                Ok(parts) => parts,
                Err(err_resp) => return err_resp,
            };
        let result = self.definition_json(uri, position, cancel);
        dispatch_session_result(id, result)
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
        let include_declaration = request
            .get("params")
            .and_then(|p| p.get("context"))
            .and_then(|c| c.get("includeDeclaration"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(true);
        let result = self.references_json(uri, position, include_declaration, cancel);
        dispatch_session_result(id, result)
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/completion` request and return a JSON-RPC response.
    pub fn handle_completion_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let (id, uri, position) =
            match validate_position_request(request, "textDocument/completion") {
                Ok(parts) => parts,
                Err(err_resp) => return err_resp,
            };
        let result = self.completion_json(uri, position, cancel);
        dispatch_session_result(id, result)
    }

    /// Unified JSON-RPC 2.0 request router for supported LSP methods.
    pub fn handle_request(&mut self, request: &JsonValue, cancel: &CancelToken) -> JsonValue {
        let id = request.get("id").cloned().unwrap_or(JsonValue::Null);
        let Some(method) = request.get("method").and_then(JsonValue::as_str) else {
            return json_rpc_error(id, -32600, "missing JSON-RPC method");
        };
        match method {
            "textDocument/documentSymbol" => self.handle_document_symbol_request(request, cancel),
            "textDocument/hover" => self.handle_hover_request(request, cancel),
            "textDocument/definition" => self.handle_definition_request(request, cancel),
            "textDocument/references" => self.handle_references_request(request, cancel),
            "textDocument/completion" => self.handle_completion_request(request, cancel),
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

fn check_cancel(cancel: &CancelToken) -> Result<(), SessionError> {
    if cancel.is_cancelled() {
        Err(SessionError::Cancelled)
    } else {
        Ok(())
    }
}

fn extract_text_document_uri(request: &JsonValue) -> Option<&str> {
    request
        .get("params")
        .and_then(|p| p.get("textDocument"))
        .and_then(|td| td.get("uri"))
        .and_then(JsonValue::as_str)
}

fn validate_position_request<'a>(
    request: &'a JsonValue,
    expected_method: &str,
) -> Result<(JsonValue, &'a str, Position), JsonValue> {
    let id = request.get("id").cloned().unwrap_or(JsonValue::Null);
    let Some(method) = request.get("method").and_then(JsonValue::as_str) else {
        return Err(json_rpc_error(id, -32600, "missing JSON-RPC method"));
    };
    if method != expected_method {
        return Err(json_rpc_error(
            id,
            -32601,
            format!("method not found: {method}"),
        ));
    }
    match extract_uri_and_position(request) {
        Ok((uri, position)) => Ok((id, uri, position)),
        Err(msg) => Err(json_rpc_error(id, -32602, msg)),
    }
}

fn extract_uri_and_position(request: &JsonValue) -> Result<(&str, Position), &'static str> {
    let uri = extract_text_document_uri(request).ok_or("missing params.textDocument.uri")?;
    let pos_val = request
        .get("params")
        .and_then(|p| p.get("position"))
        .ok_or("missing params.position")?;
    let position = Position::from_json(pos_val).ok_or("invalid params.position")?;
    Ok((uri, position))
}

fn dispatch_session_result(id: JsonValue, result: Result<JsonValue, SessionError>) -> JsonValue {
    match result {
        Ok(value) => json_rpc_result(id, value),
        Err(SessionError::Cancelled) => json_rpc_error(id, -32800, "request cancelled"),
        Err(err) => json_rpc_error(id, -32603, err.to_string()),
    }
}

fn json_rpc_result(id: JsonValue, result: JsonValue) -> JsonValue {
    let mut obj = BTreeMap::new();
    obj.insert("jsonrpc".to_owned(), JsonValue::String("2.0".to_owned()));
    obj.insert("id".to_owned(), id);
    obj.insert("result".to_owned(), result);
    JsonValue::Object(obj)
}

fn json_rpc_error(id: JsonValue, code: i32, message: impl Into<String>) -> JsonValue {
    let mut err = BTreeMap::new();
    err.insert("code".to_owned(), JsonValue::Number(f64::from(code)));
    err.insert("message".to_owned(), JsonValue::String(message.into()));

    let mut obj = BTreeMap::new();
    obj.insert("jsonrpc".to_owned(), JsonValue::String("2.0".to_owned()));
    obj.insert("id".to_owned(), id);
    obj.insert("error".to_owned(), JsonValue::Object(err));
    JsonValue::Object(obj)
}
