//! Session data types and JSON-RPC 2.0 request/response helpers.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ae_query::QueryError;

use crate::json::JsonValue;
use crate::position::{Position, Range};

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

/// Errors returned by `LspSession` operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    /// The operation was aborted because its [`CancelToken`] was cancelled.
    Cancelled,
    /// The requested document URI is not currently open in the session.
    UnknownDocument(String),
    /// The request parameters were invalid.
    InvalidParams(String),
    /// An underlying [`QueryError`] occurred.
    Query(QueryError),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("LSP request cancelled"),
            Self::UnknownDocument(uri) => write!(f, "unknown LSP document: {uri}"),
            Self::InvalidParams(msg) => write!(f, "invalid params: {msg}"),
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

pub(crate) fn check_cancel(cancel: &CancelToken) -> Result<(), SessionError> {
    if cancel.is_cancelled() {
        Err(SessionError::Cancelled)
    } else {
        Ok(())
    }
}

pub(crate) fn extract_text_document_uri(request: &JsonValue) -> Option<&str> {
    request
        .get("params")
        .and_then(|p| p.get("textDocument"))
        .and_then(|td| td.get("uri"))
        .and_then(JsonValue::as_str)
}

pub(crate) fn validate_position_request<'a>(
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

pub(crate) fn validate_uri_request<'a>(
    request: &'a JsonValue,
    expected_method: &str,
) -> Result<(JsonValue, &'a str), JsonValue> {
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
    let Some(uri) = extract_text_document_uri(request) else {
        return Err(json_rpc_error(id, -32602, "missing params.textDocument.uri"));
    };
    Ok((id, uri))
}

pub(crate) fn extract_include_declaration(request: &JsonValue) -> bool {
    request
        .get("params")
        .and_then(|p| p.get("context"))
        .and_then(|c| c.get("includeDeclaration"))
        .and_then(JsonValue::as_bool)
        .unwrap_or(true)
}

pub(crate) fn extract_new_name(request: &JsonValue) -> Option<&str> {
    request
        .get("params")
        .and_then(|p| p.get("newName"))
        .and_then(JsonValue::as_str)
}

pub(crate) fn extract_workspace_query(request: &JsonValue) -> Result<&str, &'static str> {
    match request.get("params").and_then(|p| p.get("query")) {
        None => Ok(""),
        Some(v) => v.as_str().ok_or("invalid params.query"),
    }
}

pub(crate) fn convert_diagnostics(
    text: &str,
    line_index: &crate::position::LineIndex,
    parsed: ae_query::ParseSummary,
) -> Vec<LspDiagnostic> {
    parsed
        .diagnostics
        .into_iter()
        .map(|diag| {
            let range = diag.primary.as_ref().map_or_else(
                || Range::new(Position::new(0, 0), Position::new(0, 0)),
                |label| line_index.offsets_to_range(text, label.span.range.clone()),
            );
            LspDiagnostic {
                range,
                severity: 1,
                code: diag.code,
                message: diag.message,
            }
        })
        .collect()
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

pub(crate) fn dispatch_session_result(
    id: JsonValue,
    result: Result<JsonValue, SessionError>,
) -> JsonValue {
    match result {
        Ok(value) => json_rpc_result(id, value),
        Err(SessionError::Cancelled) => json_rpc_error(id, -32800, "request cancelled"),
        Err(SessionError::InvalidParams(msg)) => json_rpc_error(id, -32602, msg),
        Err(err) => json_rpc_error(id, -32603, err.to_string()),
    }
}

pub(crate) fn json_rpc_result(id: JsonValue, result: JsonValue) -> JsonValue {
    let mut obj = BTreeMap::new();
    obj.insert("jsonrpc".to_owned(), JsonValue::String("2.0".to_owned()));
    obj.insert("id".to_owned(), id);
    obj.insert("result".to_owned(), result);
    JsonValue::Object(obj)
}

pub(crate) fn json_rpc_error(id: JsonValue, code: i32, message: impl Into<String>) -> JsonValue {
    let mut err = BTreeMap::new();
    err.insert("code".to_owned(), JsonValue::Number(f64::from(code)));
    err.insert("message".to_owned(), JsonValue::String(message.into()));

    let mut obj = BTreeMap::new();
    obj.insert("jsonrpc".to_owned(), JsonValue::String("2.0".to_owned()));
    obj.insert("id".to_owned(), id);
    obj.insert("error".to_owned(), JsonValue::Object(err));
    JsonValue::Object(obj)
}
