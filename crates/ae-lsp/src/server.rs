//! Deterministic LSP stdio JSON-RPC 2.0 server loop.

use std::collections::BTreeMap;
use std::io::{BufRead, Write};

use crate::json::JsonValue;
use crate::position::Range;
use crate::session::{CancelToken, DiagnosticsProvider, LspDiagnostic, LspSession, TextDocumentContentChangeEvent};
use crate::session_types::{extract_text_document_uri, json_rpc_error};
use crate::transport::{TransportError, read_lsp_message, write_lsp_message};

/// Summary statistics returned when [`serve_stdio`] terminates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServerStats {
    /// Total framed JSON-RPC messages read from the input stream.
    pub messages_read: u64,
    /// Total JSON-RPC requests dispatched through [`LspSession::handle_request`].
    pub requests_handled: u64,
    /// Total JSON-RPC notifications processed.
    pub notifications_handled: u64,
    /// Total malformed JSON payloads that produced a `-32700` parse error response.
    pub parse_errors: u64,
    /// Total `textDocument/publishDiagnostics` notifications emitted.
    pub diagnostics_published: u64,
    /// Whether a `shutdown` request was received.
    pub shutdown_received: bool,
    /// Whether an `exit` notification terminated the server loop.
    pub exited_cleanly: bool,
}

/// Run a deterministic LSP stdio server loop over `reader` and `writer`.
///
/// Reads `Content-Length`-framed JSON-RPC 2.0 messages, routes requests through
/// [`LspSession::handle_request`], processes document lifecycle notifications
/// (`initialized`, `textDocument/didOpen`, `textDocument/didChange`,
/// `textDocument/didClose`, `exit`), emits `textDocument/publishDiagnostics`
/// notifications, and recovers from malformed JSON payloads by returning `-32700`
/// parse errors.
///
/// # Errors
///
/// Returns [`TransportError`] if framing fails or an I/O error occurs on `reader` or `writer`.
pub fn serve_stdio<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
) -> Result<ServerStats, TransportError> {
    serve_stdio_with_provider(reader, writer, None)
}

/// Run the stdio server loop with a host-injected diagnostics provider.
///
/// Identical to [`serve_stdio`], except every `publishDiagnostics` payload is
/// produced by `provider` (the CLI bridges `ae-compiler`'s front end here) so
/// editor diagnostics carry compiler codes and full spans.
pub fn serve_stdio_with_provider<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    provider: Option<DiagnosticsProvider>,
) -> Result<ServerStats, TransportError> {
    let mut session = LspSession::new();
    session.set_diagnostics_provider(provider);
    let cancel = CancelToken::new();
    let mut stats = ServerStats::default();

    while let Some(raw) = read_lsp_message(reader)? {
        stats.messages_read += 1;

        let msg = match JsonValue::parse(&raw) {
            Ok(val) => val,
            Err(err) => {
                stats.parse_errors += 1;
                let resp = json_rpc_error(JsonValue::Null, -32700, format!("parse error: {err}"));
                write_json_message(writer, &resp)?;
                continue;
            }
        };

        if msg.as_object().is_none() {
            let resp = json_rpc_error(
                JsonValue::Null,
                -32600,
                "invalid JSON-RPC request: expected object",
            );
            write_json_message(writer, &resp)?;
            continue;
        }

        if msg.get("id").is_some() {
            if msg.get("method").and_then(JsonValue::as_str) == Some("shutdown") {
                stats.shutdown_received = true;
            }
            let response = session.handle_request(&msg, &cancel);
            stats.requests_handled += 1;
            write_json_message(writer, &response)?;
            continue;
        }

        let Some(method) = msg.get("method").and_then(JsonValue::as_str) else {
            let resp = json_rpc_error(JsonValue::Null, -32600, "missing JSON-RPC method");
            write_json_message(writer, &resp)?;
            continue;
        };

        stats.notifications_handled += 1;
        match method {
            "exit" => {
                stats.exited_cleanly = true;
                break;
            }
            "initialized" => {}
            // The server loop is deterministic and single-threaded: a cancel
            // request aborts every subsequent query with -32800, matching the
            // legacy in-crate server's observable contract.
            "$/cancelRequest" => {
                cancel.cancel();
            }
            "textDocument/didOpen" => {
                handle_did_open(&mut session, &msg, &cancel, writer, &mut stats)?;
            }
            "textDocument/didChange" => {
                handle_did_change(&mut session, &msg, &cancel, writer, &mut stats)?;
            }
            "textDocument/didClose" => {
                handle_did_close(&mut session, &msg, writer, &mut stats)?;
            }
            _ => {}
        }
    }

    Ok(stats)
}

fn write_json_message<W: Write>(writer: &mut W, value: &JsonValue) -> Result<(), TransportError> {
    write_lsp_message(writer, &value.serialize())?;
    Ok(())
}

fn handle_did_open<W: Write>(
    session: &mut LspSession,
    msg: &JsonValue,
    cancel: &CancelToken,
    writer: &mut W,
    stats: &mut ServerStats,
) -> Result<(), TransportError> {
    let Some(td) = msg.get("params").and_then(|p| p.get("textDocument")) else {
        return Ok(());
    };
    let Some(uri) = td.get("uri").and_then(JsonValue::as_str) else {
        return Ok(());
    };
    let Some(text) = td.get("text").and_then(JsonValue::as_str) else {
        return Ok(());
    };
    let version = td.get("version").and_then(JsonValue::as_i64).unwrap_or(0);

    session.did_open(uri, version, text);
    emit_diagnostics(session, uri, Some(version), cancel, writer, stats)
}

fn handle_did_change<W: Write>(
    session: &mut LspSession,
    msg: &JsonValue,
    cancel: &CancelToken,
    writer: &mut W,
    stats: &mut ServerStats,
) -> Result<(), TransportError> {
    let Some(params) = msg.get("params") else {
        return Ok(());
    };
    let Some(td) = params.get("textDocument") else {
        return Ok(());
    };
    let Some(uri) = td.get("uri").and_then(JsonValue::as_str) else {
        return Ok(());
    };
    let Some(raw_changes) = params.get("contentChanges").and_then(JsonValue::as_array) else {
        return Ok(());
    };

    let Some(changes) = parse_content_changes(raw_changes) else {
        return Ok(());
    };

    let prev_version = session.document_version(uri).unwrap_or(i64::MIN);
    let next_version = td
        .get("version")
        .and_then(JsonValue::as_i64)
        .unwrap_or_else(|| prev_version + 1);

    // Stale versions (an older client change arriving out of order) still
    // update the document, but must not overwrite a newer published result.
    if session.did_change(uri, next_version, &changes).is_ok() && next_version >= prev_version {
        emit_diagnostics(session, uri, Some(next_version), cancel, writer, stats)?;
    }
    Ok(())
}

fn handle_did_close<W: Write>(
    session: &mut LspSession,
    msg: &JsonValue,
    writer: &mut W,
    stats: &mut ServerStats,
) -> Result<(), TransportError> {
    let Some(uri) = extract_text_document_uri(msg) else {
        return Ok(());
    };
    session.did_close(uri);
    let notif = publish_diagnostics_notification(uri, None, &[]);
    write_json_message(writer, &notif)?;
    stats.diagnostics_published += 1;
    Ok(())
}

fn emit_diagnostics<W: Write>(
    session: &mut LspSession,
    uri: &str,
    version: Option<i64>,
    cancel: &CancelToken,
    writer: &mut W,
    stats: &mut ServerStats,
) -> Result<(), TransportError> {
    if let Ok(diags) = session.diagnostics(uri, cancel) {
        let notif = publish_diagnostics_notification(uri, version, &diags);
        write_json_message(writer, &notif)?;
        stats.diagnostics_published += 1;
    }
    Ok(())
}

fn parse_content_changes(raw_changes: &[JsonValue]) -> Option<Vec<TextDocumentContentChangeEvent>> {
    let mut events = Vec::with_capacity(raw_changes.len());
    for change in raw_changes {
        let text = change.get("text").and_then(JsonValue::as_str)?;
        let range = match change.get("range") {
            None | Some(JsonValue::Null) => None,
            Some(val) => Some(Range::from_json(val)?),
        };
        events.push(TextDocumentContentChangeEvent {
            range,
            text: text.to_owned(),
        });
    }
    Some(events)
}

fn publish_diagnostics_notification(
    uri: &str,
    version: Option<i64>,
    diagnostics: &[LspDiagnostic],
) -> JsonValue {
    let mut params = BTreeMap::new();
    params.insert("uri".to_owned(), JsonValue::String(uri.to_owned()));
    if let Some(v) = version {
        #[allow(clippy::cast_precision_loss)]
        params.insert("version".to_owned(), JsonValue::Number(v as f64));
    }
    params.insert(
        "diagnostics".to_owned(),
        JsonValue::Array(diagnostics.iter().map(LspDiagnostic::to_json).collect()),
    );

    let mut obj = BTreeMap::new();
    obj.insert("jsonrpc".to_owned(), JsonValue::String("2.0".to_owned()));
    obj.insert(
        "method".to_owned(),
        JsonValue::String("textDocument/publishDiagnostics".to_owned()),
    );
    obj.insert("params".to_owned(), JsonValue::Object(params));
    JsonValue::Object(obj)
}
