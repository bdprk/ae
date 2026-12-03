use std::collections::BTreeMap;
use std::io::Cursor;

use ae_lsp::{
    CancelToken, JsonValue, LspSession, Range, TextDocumentContentChangeEvent, TransportError,
    read_lsp_message, write_lsp_message,
};

fn rpc_request(id: i64, method: &str, params: JsonValue) -> JsonValue {
    let mut obj = BTreeMap::new();
    obj.insert("jsonrpc".to_owned(), JsonValue::String("2.0".to_owned()));
    obj.insert("id".to_owned(), JsonValue::Number(id as f64));
    obj.insert("method".to_owned(), JsonValue::String(method.to_owned()));
    obj.insert("params".to_owned(), params);
    JsonValue::Object(obj)
}

fn text_doc_params(uri: &str) -> JsonValue {
    let mut td = BTreeMap::new();
    td.insert("uri".to_owned(), JsonValue::String(uri.to_owned()));
    let mut params = BTreeMap::new();
    params.insert("textDocument".to_owned(), JsonValue::Object(td));
    JsonValue::Object(params)
}

#[test]
fn transport_roundtrip_ascii_cjk_emoji_and_multi_message_stream() {
    let msg1 = r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#;
    let msg2 = r#"{"jsonrpc":"2.0","id":2,"text":"你好世界 🚀✨ café"}"#;

    let mut wire = Vec::new();
    write_lsp_message(&mut wire, msg1).expect("write msg1");
    write_lsp_message(&mut wire, msg2).expect("write msg2");

    let wire_str = std::str::from_utf8(&wire).expect("valid utf8 wire");
    assert!(wire_str.contains(&format!("Content-Length: {}\r\n\r\n{}", msg1.len(), msg1)));
    assert!(wire_str.contains(&format!("Content-Length: {}\r\n\r\n{}", msg2.len(), msg2)));
    assert_ne!(msg2.len(), msg2.chars().count());

    let mut cursor = Cursor::new(wire);
    assert_eq!(
        read_lsp_message(&mut cursor).expect("read msg1").as_deref(),
        Some(msg1)
    );
    assert_eq!(
        read_lsp_message(&mut cursor).expect("read msg2").as_deref(),
        Some(msg2)
    );
    assert_eq!(read_lsp_message(&mut cursor).expect("clean EOF"), None);
}

#[test]
fn transport_handles_case_insensitive_content_length_and_extra_headers() {
    let body = r#"{"ok":true}"#;
    let raw = format!(
        "Content-Type: application/vscode-jsonrpc; charset=utf-8\r\n\
         content-length: {}\r\n\
         X-Custom-Header: ignored\r\n\
         \r\n\
         {}",
        body.len(),
        body
    );
    let mut cursor = Cursor::new(raw.into_bytes());
    assert_eq!(
        read_lsp_message(&mut cursor).expect("read").as_deref(),
        Some(body)
    );
    assert_eq!(read_lsp_message(&mut cursor).expect("eof"), None);
}

#[test]
fn transport_rejects_malformed_and_truncated_frames() {
    let mut truncated_header = Cursor::new(b"Content-Length: 5\r\n".to_vec());
    assert!(matches!(
        read_lsp_message(&mut truncated_header),
        Err(TransportError::UnexpectedEof)
    ));

    let mut truncated_body = Cursor::new(b"Content-Length: 10\r\n\r\nhello".to_vec());
    assert!(matches!(
        read_lsp_message(&mut truncated_body),
        Err(TransportError::UnexpectedEof)
    ));

    let mut missing_len = Cursor::new(b"Content-Type: text/plain\r\n\r\n{}".to_vec());
    assert!(matches!(
        read_lsp_message(&mut missing_len),
        Err(TransportError::MissingContentLength)
    ));

    let mut bad_len = Cursor::new(b"Content-Length: nope\r\n\r\n{}".to_vec());
    assert!(matches!(
        read_lsp_message(&mut bad_len),
        Err(TransportError::InvalidContentLength(_))
    ));

    let mut bad_header = Cursor::new(b"NotAValidHeader\r\n\r\n{}".to_vec());
    assert!(matches!(
        read_lsp_message(&mut bad_header),
        Err(TransportError::InvalidHeader(_))
    ));

    let mut bare_lf = Cursor::new(b"Content-Length: 2\n\n{}".to_vec());
    assert!(matches!(
        read_lsp_message(&mut bare_lf),
        Err(TransportError::InvalidHeader(_))
    ));

    let mut invalid_utf8 = Cursor::new(b"Content-Length: 2\r\n\r\n\xff\xfe".to_vec());
    assert!(matches!(
        read_lsp_message(&mut invalid_utf8),
        Err(TransportError::InvalidUtf8(_))
    ));
}

#[test]
fn lifecycle_initialize_and_shutdown_via_handle_request() {
    let mut session = LspSession::new();
    let cancel = CancelToken::new();

    let init_req = rpc_request(1, "initialize", JsonValue::Object(BTreeMap::new()));
    let init_resp = session.handle_request(&init_req, &cancel);
    assert_eq!(init_resp.get("id").and_then(JsonValue::as_i64), Some(1));
    let result = init_resp.get("result").expect("initialize result");

    let server_info = result.get("serverInfo").expect("serverInfo");
    assert_eq!(
        server_info.get("name").and_then(JsonValue::as_str),
        Some("ae-lsp")
    );

    let caps = result.get("capabilities").expect("capabilities");
    assert!(caps.get("textDocumentSync").is_some());
    assert_eq!(
        caps.get("documentSymbolProvider").and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        caps.get("hoverProvider").and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        caps.get("definitionProvider").and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        caps.get("referencesProvider").and_then(JsonValue::as_bool),
        Some(true)
    );
    assert!(caps.get("completionProvider").is_some());
    assert_eq!(
        caps.get("renameProvider")
            .and_then(|r| r.get("prepareProvider"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        caps.get("workspaceSymbolProvider").and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        caps.get("documentFormattingProvider")
            .and_then(JsonValue::as_bool),
        Some(true)
    );

    let shutdown_req = rpc_request(2, "shutdown", JsonValue::Null);
    let shutdown_resp = session.handle_request(&shutdown_req, &cancel);
    assert_eq!(shutdown_resp.get("id").and_then(JsonValue::as_i64), Some(2));
    assert_eq!(shutdown_resp.get("result"), Some(&JsonValue::Null));
}

#[test]
fn formatting_clean_and_empty_documents_return_empty_edits() {
    let mut session = LspSession::new();
    let cancel = CancelToken::new();

    session.did_open("file:///clean.ae", 1, "fn main() {}\n");
    let clean_req = rpc_request(
        1,
        "textDocument/formatting",
        text_doc_params("file:///clean.ae"),
    );
    let clean_resp = session.handle_request(&clean_req, &cancel);
    assert_eq!(
        clean_resp.get("result").and_then(JsonValue::as_array),
        Some([].as_slice())
    );

    session.did_open("file:///empty.ae", 1, "");
    let empty_req = rpc_request(
        2,
        "textDocument/formatting",
        text_doc_params("file:///empty.ae"),
    );
    let empty_resp = session.handle_request(&empty_req, &cancel);
    assert_eq!(
        empty_resp.get("result").and_then(JsonValue::as_array),
        Some([].as_slice())
    );
}

#[test]
fn formatting_normalizes_whitespace_crlf_trailing_newline_with_utf16_end_range() {
    let mut session = LspSession::new();
    let cancel = CancelToken::new();
    let uri = "file:///dirty.ae";

    // Last line has CJK + supplementary-plane emoji (😀 = 2 UTF-16 code units)
    // and no trailing newline.
    let dirty = "fn main() {   \r\n    let s = \"你好😀\";\t \r\n}// end 😀";
    session.did_open(uri, 1, dirty);

    let req = rpc_request(10, "textDocument/formatting", text_doc_params(uri));
    let resp = session.handle_request(&req, &cancel);
    let edits = resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("TextEdit[]");
    assert_eq!(edits.len(), 1);

    let edit = &edits[0];
    let range = Range::from_json(edit.get("range").expect("range")).expect("valid range");
    let new_text = edit
        .get("newText")
        .and_then(JsonValue::as_str)
        .expect("newText")
        .to_owned();

    assert_eq!(range.start.line, 0);
    assert_eq!(range.start.character, 0);
    assert_eq!(range.end.line, 2);
    // "}// end " (8) + "😀" (2 UTF-16 code units) = 10
    assert_eq!(range.end.character, 10);

    let expected = "fn main() {\n    let s = \"你好😀\";\n}// end 😀\n";
    assert_eq!(new_text, expected);

    // Applying the returned TextEdit via incremental did_change yields the exact clean text.
    session
        .did_change(
            uri,
            2,
            &[TextDocumentContentChangeEvent::incremental(range, new_text)],
        )
        .expect("apply formatting edit");
    assert_eq!(session.document_text(uri), Some(expected));

    // Re-formatting now returns [].
    let resp2 = session.handle_request(&req, &cancel);
    assert_eq!(
        resp2.get("result").and_then(JsonValue::as_array),
        Some([].as_slice())
    );
}
