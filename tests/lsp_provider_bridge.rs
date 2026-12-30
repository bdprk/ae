//! End-to-end coverage of the `ae-lsp` stdio server loop behind the
//! diagnostics-provider bridge (plan §4.4's LSP cutover preparation).
//!
//! The CLI still ships the legacy in-crate server until `ae-lsp` reaches
//! feature parity (foldingRange, inlayHint, semanticTokens, documentHighlight,
//! selectionRange, code-action suggestions); this file pins the protocol-level
//! contract of the replacement loop and of the `ae-compiler` diagnostics
//! bridge it will receive, so the cutover has a green target to land on.

use std::io::Cursor;
use std::sync::Arc;

use ae_compiler::frontend::check_source_diagnostic;
use ae_lsp::{
    JsonValue, LineIndex, LspDiagnostic, Position, Range, read_lsp_message,
    serve_stdio_with_provider,
};

/// The bridge the CLI will install: the first front-end diagnostic, with its
/// code and full span, becomes the published LSP diagnostic.
fn provider(text: &str) -> Vec<LspDiagnostic> {
    let Err(diagnostic) = check_source_diagnostic(text) else {
        return Vec::new();
    };
    let index = LineIndex::new(text);
    let offsets = diagnostic.primary.map_or(0..0, |label| label.span.range);
    let start = index.offset_to_position(text, offsets.start);
    let end = index.offset_to_position(text, offsets.end);
    vec![LspDiagnostic {
        range: Range { start, end },
        severity: 1,
        code: diagnostic.code,
        message: diagnostic.message,
    }]
}

fn frame(msg: &str) -> String {
    format!("Content-Length: {}\r\n\r\n{}", msg.len(), msg)
}

/// Run the server loop over `messages` and return every framed output.
fn run(messages: &[&str]) -> Vec<JsonValue> {
    let mut input = String::new();
    for msg in messages {
        input.push_str(&frame(msg));
    }
    let mut reader = Cursor::new(input.into_bytes());
    let mut output = Vec::new();
    let provider: ae_lsp::session::DiagnosticsProvider = Arc::new(provider);
    serve_stdio_with_provider(&mut reader, &mut output, Some(provider)).unwrap();
    let mut out_reader = Cursor::new(output);
    let mut responses = Vec::new();
    while let Ok(Some(raw)) = read_lsp_message(&mut out_reader) {
        responses.push(JsonValue::parse(&raw).expect("server output is valid JSON"));
    }
    responses
}

#[test]
fn lsp_initialize_and_capabilities() {
    let resps = run(&[r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#]);
    assert_eq!(resps.len(), 1);
    let val = &resps[0];
    assert_eq!(val.get("id").and_then(|v| v.as_i64()), Some(1));
    let caps = val.get("result").and_then(|r| r.get("capabilities")).unwrap();
    let sync = caps.get("textDocumentSync").unwrap();
    assert_eq!(sync.get("openClose"), Some(&JsonValue::Bool(true)));
    assert_eq!(sync.get("change").and_then(|v| v.as_i64()), Some(2));
    assert_eq!(caps.get("hoverProvider"), Some(&JsonValue::Bool(true)));
    assert_eq!(caps.get("definitionProvider"), Some(&JsonValue::Bool(true)));
}

#[test]
fn lsp_text_sync_with_multibyte_and_diagnostics() {
    let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///test.ae","version":1,"text":"fn main() {\n    let s = \"你好世界\";\n    print(s);\n}"}}}"#;
    let change_invalid = r#"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":"file:///test.ae","version":2},"contentChanges":[{"text":"fn main() {\n    let s = \"bad escape \\q\";\n}"}]}}"#;
    let resps = run(&[open, change_invalid]);
    assert_eq!(resps.len(), 2);
    for val in &resps {
        assert_eq!(val.get("method").and_then(|m| m.as_str()), Some("textDocument/publishDiagnostics"));
    }
    let diags = resps[1]
        .get("params")
        .and_then(|p| p.get("diagnostics"))
        .and_then(|d| d.as_array())
        .unwrap();
    assert!(!diags.is_empty());
}

#[test]
fn lsp_line_index_multibyte_offset_conversion() {
    let text = "a\n你好\nb";
    let index = LineIndex::new(text);
    let pos = index.offset_to_position(text, 5);
    assert_eq!(pos, Position::new(1, 1));
    let off = index.position_to_offset(text, Position::new(1, 2));
    assert_eq!(off, 8);
}

#[test]
fn lsp_cancel_stale_request() {
    let resps = run(&[
        r#"{"jsonrpc":"2.0","method":"$/cancelRequest","params":{"id":99}}"#,
        r#"{"jsonrpc":"2.0","id":99,"method":"initialize","params":{}}"#,
    ]);
    // The cancellation notification itself produces no response.
    assert_eq!(resps.len(), 1);
    let err_code = resps[0].get("error").and_then(|e| e.get("code")).and_then(|c| c.as_i64()).unwrap();
    assert_eq!(err_code, -32800);
}

#[test]
fn lsp_positions_use_utf16_and_clamp_before_crlf() {
    let text = "a😀b\r\nnext";
    let index = LineIndex::new(text);
    for (offset, character) in [(0, 0), (1, 1), (5, 3), (6, 4)] {
        let position = Position::new(0, character);
        assert_eq!(index.offset_to_position(text, offset), position);
        assert_eq!(index.position_to_offset(text, position), offset);
    }
    // Inside the surrogate pair: floors to the emoji's starting offset.
    assert_eq!(index.position_to_offset(text, Position::new(0, 2)), 1);
    // Past the line end: clamps before the CRLF.
    assert_eq!(index.position_to_offset(text, Position::new(0, 99)), 6);
    assert_eq!(index.offset_to_position(text, 7), Position::new(0, 4));
}

#[test]
fn lsp_publishes_current_diagnostics_and_clears_them_on_close() {
    let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///test.ae","version":3,"text":"fn main() { print(missing); }"}}}"#;
    let stale = r#"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":"file:///test.ae","version":2},"contentChanges":[{"text":"fn main() {}"}]}}"#;
    let change = stale.replace("\"version\":2", "\"version\":4");
    let close = r#"{"jsonrpc":"2.0","method":"textDocument/didClose","params":{"textDocument":{"uri":"file:///test.ae"}}}"#;
    let resps = run(&[open, stale, &change, close]);
    // The stale (version 2) change updates the document but publishes
    // nothing: three outputs for four lifecycle events.
    assert_eq!(resps.len(), 3);

    let params = resps[0].get("params").unwrap();
    assert_eq!(params.get("uri").and_then(JsonValue::as_str), Some("file:///test.ae"));
    assert_eq!(params.get("version").and_then(JsonValue::as_i64), Some(3));
    assert!(!params.get("diagnostics").unwrap().as_array().unwrap().is_empty());

    let params = resps[1].get("params").unwrap();
    assert_eq!(params.get("version").and_then(JsonValue::as_i64), Some(4));
    assert!(params.get("diagnostics").unwrap().as_array().unwrap().is_empty());

    let params = resps[2].get("params").unwrap();
    assert_eq!(params.get("uri").and_then(JsonValue::as_str), Some("file:///test.ae"));
    assert!(params.get("diagnostics").unwrap().as_array().unwrap().is_empty());
}

#[test]
fn lsp_preserves_compiler_code_and_full_span_after_a_surrogate_pair() {
    let text = "fn main() { print(\"😀\"); print(missing); }";
    let start = text.find("missing").unwrap();
    let diagnostics = provider(text);
    assert_eq!(diagnostics.len(), 1);
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic.code.as_deref(), Some("E0101"));
    assert_eq!(diagnostic.range.start, Position::new(0, text[..start].encode_utf16().count() as u32));
    assert_eq!(diagnostic.range.end.character, diagnostic.range.start.character + 7);
}

#[test]
fn lsp_feature_requests_dispatch_through_the_server_loop() {
    let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///test.ae","version":1,"text":"fn compute() -> i64 { return 42; }\nfn main() {\n    print(compute());\n}"}}}"#;
    let definition = r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/definition","params":{"textDocument":{"uri":"file:///test.ae"},"position":{"line":2,"character":12}}}"#;
    let hover = r#"{"jsonrpc":"2.0","id":4,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///test.ae"},"position":{"line":0,"character":5}}}"#;
    let completion = r#"{"jsonrpc":"2.0","id":5,"method":"textDocument/completion","params":{"textDocument":{"uri":"file:///test.ae"},"position":{"line":2,"character":10}}}"#;
    let rename = r#"{"jsonrpc":"2.0","id":6,"method":"textDocument/rename","params":{"textDocument":{"uri":"file:///test.ae"},"position":{"line":0,"character":4},"newName":"answer"}}"#;
    let references = r#"{"jsonrpc":"2.0","id":7,"method":"textDocument/references","params":{"textDocument":{"uri":"file:///test.ae"},"position":{"line":0,"character":4},"context":{"includeDeclaration":true}}}"#;
    let symbols = r#"{"jsonrpc":"2.0","id":8,"method":"textDocument/documentSymbol","params":{"textDocument":{"uri":"file:///test.ae"}}}"#;
    let code_actions = r#"{"jsonrpc":"2.0","id":9,"method":"textDocument/codeAction","params":{"textDocument":{"uri":"file:///test.ae"},"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"context":{"diagnostics":[]}}}"#;
    let resps = run(&[open, definition, hover, completion, rename, references, symbols, code_actions]);
    // One publish for the didOpen, then one response per request.
    assert_eq!(resps.len(), 8);
    // Definition resolves `compute` to its declaration on line 0.
    let result = resps[1].get("result").unwrap();
    assert_eq!(result.get("uri").and_then(|u| u.as_str()), Some("file:///test.ae"));
    assert_eq!(result.get("range").and_then(|r| r.get("start")).and_then(|s| s.get("line")).and_then(|l| l.as_i64()), Some(0));
    // Every feature request dispatches without a JSON-RPC-level error.
    for (index, val) in resps.iter().enumerate().skip(1) {
        assert!(val.get("error").is_none(), "response {index} errored: {val:?}");
    }
}
#[test]
fn moved_binding_preserves_mir_code_and_utf16_range_in_an_unsaved_buffer() {
    let text = "fn main() {\r\n    let note = \"hi\"; let other = note; print(\"😀\"); print(note);\r\n}";
    let line = text.lines().nth(1).unwrap();
    let start = line[..line.rfind("note").unwrap()].encode_utf16().count() as u32;
    let diagnostics = provider(text);
    assert_eq!(diagnostics.len(), 1);
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic.code.as_deref(), Some("E0102"));
    assert_eq!(diagnostic.range.start, Position::new(1, start));
    assert_eq!(diagnostic.range.end, Position::new(1, start + 4));
}
