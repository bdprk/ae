use ae_lsp::{
    CancelToken, JsonValue, LineIndex, LspSession, LspSymbolKind, Position, Range,
    TextDocumentContentChangeEvent,
};
use ae_query::QueryKind;

fn assert_range_contains(outer: Range, inner: Range) {
    assert!(
        inner.start >= outer.start && inner.end <= outer.end && inner.start <= inner.end,
        "expected {inner:?} to be contained in {outer:?}"
    );
}

#[test]
fn document_symbol_extracts_all_kinds_children_and_lsp_json_with_crlf_and_surrogates() {
    let mut session = LspSession::new();
    let uri = "file:///symbols.ae";
    // Use CRLF line endings and surrogate-pair emoji + CJK in comments to verify UTF-16 columns.
    let src = concat!(
        "// 😀中文\r\n",
        "pub struct Point {\r\n",
        "    x: i64,\r\n",
        "    y: i64,\r\n",
        "}\r\n",
        "enum Color {\r\n",
        "    Red,\r\n",
        "    Rgb(i64, i64, i64),\r\n",
        "}\r\n",
        "trait Drawable {\r\n",
        "    fn draw(self) -> i64;\r\n",
        "}\r\n",
        "impl Drawable for Point {\r\n",
        "    fn draw(self) -> i64 {\r\n",
        "        return 0;\r\n",
        "    }\r\n",
        "}\r\n",
        "/* 🚀 */ pub fn helper(p: Point) -> i64 {\r\n",
        "    return p.x;\r\n",
        "}\r\n",
    );
    session.did_open(uri, 1, src);

    let cancel = CancelToken::new();
    let symbols = session
        .document_symbols(uri, &cancel)
        .expect("document_symbols succeeds");

    assert_eq!(symbols.len(), 5);

    // 1. Struct Point with 2 fields
    assert_eq!(symbols[0].name, "Point");
    assert_eq!(symbols[0].kind, LspSymbolKind::Struct);
    assert!(symbols[0].public);
    assert_eq!(symbols[0].detail.as_deref(), Some("pub"));
    assert_eq!(symbols[0].selection_range, Range::new(Position::new(1, 11), Position::new(1, 16)));
    assert_range_contains(symbols[0].range, symbols[0].selection_range);
    assert_eq!(symbols[0].children.len(), 2);
    assert_eq!(symbols[0].children[0].name, "x");
    assert_eq!(symbols[0].children[0].kind, LspSymbolKind::Field);
    assert_eq!(symbols[0].children[1].name, "y");
    assert_eq!(symbols[0].children[1].kind, LspSymbolKind::Field);

    // 2. Enum Color with 2 variants
    assert_eq!(symbols[1].name, "Color");
    assert_eq!(symbols[1].kind, LspSymbolKind::Enum);
    assert!(!symbols[1].public);
    assert_eq!(symbols[1].detail, None);
    assert_eq!(symbols[1].selection_range, Range::new(Position::new(5, 5), Position::new(5, 10)));
    assert_range_contains(symbols[1].range, symbols[1].selection_range);
    assert_eq!(symbols[1].children.len(), 2);
    assert_eq!(symbols[1].children[0].name, "Red");
    assert_eq!(symbols[1].children[0].kind, LspSymbolKind::EnumMember);
    assert_eq!(symbols[1].children[1].name, "Rgb");
    assert_eq!(symbols[1].children[1].kind, LspSymbolKind::EnumMember);

    // 3. Trait Drawable with 1 method
    assert_eq!(symbols[2].name, "Drawable");
    assert_eq!(symbols[2].kind, LspSymbolKind::Trait);
    assert_range_contains(symbols[2].range, symbols[2].selection_range);
    assert_eq!(symbols[2].children.len(), 1);
    assert_eq!(symbols[2].children[0].name, "draw");
    assert_eq!(symbols[2].children[0].kind, LspSymbolKind::Method);

    // 4. Impl
    assert_eq!(symbols[3].kind, LspSymbolKind::Impl);
    assert_range_contains(symbols[3].range, symbols[3].selection_range);

    // 5. Function helper after "/* 🚀 */ " (UTF-16 length: "/* " (3) + "🚀" (2) + " */ pub fn " (11) = 16)
    assert_eq!(symbols[4].name, "helper");
    assert_eq!(symbols[4].kind, LspSymbolKind::Function);
    assert!(symbols[4].public);
    assert_eq!(
        symbols[4].selection_range,
        Range::new(Position::new(17, 16), Position::new(17, 22))
    );
    assert_range_contains(symbols[4].range, symbols[4].selection_range);

    // Verify LSP DocumentSymbol[] JSON structure and round-trip Range parsing.
    let json = session
        .document_symbols_json(uri, &cancel)
        .expect("document_symbols_json succeeds");
    let arr = json.as_array().expect("DocumentSymbol[] is JSON array");
    assert_eq!(arr.len(), 5);

    // Struct -> kind 23, Field -> kind 8
    assert_eq!(arr[0].get("name").and_then(JsonValue::as_str), Some("Point"));
    assert_eq!(arr[0].get("kind").and_then(JsonValue::as_u64), Some(23));
    assert_eq!(arr[0].get("detail").and_then(JsonValue::as_str), Some("pub"));
    let parsed_sel = Range::from_json(arr[0].get("selectionRange").expect("selectionRange"))
        .expect("valid Range JSON");
    assert_eq!(parsed_sel, symbols[0].selection_range);
    let struct_children = arr[0]
        .get("children")
        .and_then(JsonValue::as_array)
        .expect("struct children");
    assert_eq!(struct_children[0].get("kind").and_then(JsonValue::as_u64), Some(8));

    // Enum -> kind 10, EnumMember -> kind 22
    assert_eq!(arr[1].get("kind").and_then(JsonValue::as_u64), Some(10));
    let enum_children = arr[1]
        .get("children")
        .and_then(JsonValue::as_array)
        .expect("enum children");
    assert_eq!(enum_children[0].get("kind").and_then(JsonValue::as_u64), Some(22));

    // Trait -> kind 11, Method -> kind 6
    assert_eq!(arr[2].get("kind").and_then(JsonValue::as_u64), Some(11));
    let trait_children = arr[2]
        .get("children")
        .and_then(JsonValue::as_array)
        .expect("trait children");
    assert_eq!(trait_children[0].get("kind").and_then(JsonValue::as_u64), Some(6));

    // Impl -> kind 5, Function -> kind 12
    assert_eq!(arr[3].get("kind").and_then(JsonValue::as_u64), Some(5));
    assert_eq!(arr[4].get("kind").and_then(JsonValue::as_u64), Some(12));
}

#[test]
fn document_symbol_json_rpc_request_dispatch_and_errors() {
    let mut session = LspSession::new();
    let uri = "file:///rpc.ae";
    session.did_open(uri, 1, "fn alpha() {}\n");

    let cancel = CancelToken::new();
    let req = JsonValue::parse(
        r#"{"jsonrpc":"2.0","id":7,"method":"textDocument/documentSymbol","params":{"textDocument":{"uri":"file:///rpc.ae"}}}"#,
    )
    .expect("valid JSON-RPC request");
    let resp = session.handle_document_symbol_request(&req, &cancel);
    assert_eq!(resp.get("jsonrpc").and_then(JsonValue::as_str), Some("2.0"));
    assert_eq!(resp.get("id").and_then(JsonValue::as_i64), Some(7));
    let result = resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("result array");
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].get("name").and_then(JsonValue::as_str), Some("alpha"));

    // Cancelled request -> JSON-RPC -32800
    let cancelled = CancelToken::new();
    cancelled.cancel();
    let err_resp = session.handle_document_symbol_request(&req, &cancelled);
    assert_eq!(
        err_resp
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32800)
    );

    // Unknown method -> JSON-RPC -32601
    let bad_method = JsonValue::parse(r#"{"jsonrpc":"2.0","id":8,"method":"textDocument/hover"}"#)
        .expect("valid JSON");
    let bad_method_resp = session.handle_document_symbol_request(&bad_method, &cancel);
    assert_eq!(
        bad_method_resp
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32601)
    );

    // Missing params -> JSON-RPC -32602
    let bad_params =
        JsonValue::parse(r#"{"jsonrpc":"2.0","id":9,"method":"textDocument/documentSymbol","params":{}}"#)
            .expect("valid JSON");
    let bad_params_resp = session.handle_document_symbol_request(&bad_params, &cancel);
    assert_eq!(
        bad_params_resp
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32602)
    );
}

#[test]
fn position_crlf_trailing_eof_and_json_roundtrip_edge_cases() {
    let text = "ab\r\n\u{20000}😀\r\n";
    let idx = LineIndex::new(text);
    // 3 lines: "ab", "\u{20000}😀", "" (EOF after trailing CRLF)
    assert_eq!(idx.line_count(), 3);

    // Trailing EOF offset maps to line 2, col 0
    assert_eq!(idx.offset_to_position(text, text.len()), Position::new(2, 0));
    assert_eq!(idx.position_to_offset(text, Position::new(2, 0)), text.len());
    assert_eq!(idx.position_to_offset(text, Position::new(2, 99)), text.len());
    assert_eq!(idx.position_to_offset(text, Position::new(u32::MAX, u32::MAX)), text.len());

    // Out-of-range UTF-16 column on line 0 clamps before "\r\n" (offset 2), not inside "\r\n"
    assert_eq!(idx.position_to_offset(text, Position::new(0, 50)), 2);
    // Offset at '\r' (2) and '\n' (3) both clamp to (0, 2)
    assert_eq!(idx.offset_to_position(text, 2), Position::new(0, 2));
    assert_eq!(idx.offset_to_position(text, 3), Position::new(0, 2));

    // Line 1: '\u{20000}' (bytes 4..8, 2 UTF-16 units) + '😀' (bytes 8..12, 2 UTF-16 units)
    assert_eq!(idx.position_to_offset(text, Position::new(1, 0)), 4);
    assert_eq!(idx.position_to_offset(text, Position::new(1, 1)), 4);
    assert_eq!(idx.position_to_offset(text, Position::new(1, 2)), 8);
    assert_eq!(idx.position_to_offset(text, Position::new(1, 3)), 8);
    assert_eq!(idx.position_to_offset(text, Position::new(1, 4)), 12);
    assert_eq!(idx.position_to_offset(text, Position::new(1, 99)), 12);

    // Position/Range JSON round-trip and invalid input rejection
    let range = Range::new(Position::new(1, 2), Position::new(1, 4));
    let json = range.to_json();
    assert_eq!(Range::from_json(&json), Some(range));
    let negative = JsonValue::parse(r#"{"line":-1,"character":0}"#).expect("valid JSON");
    assert_eq!(Position::from_json(&negative), None);
}

#[test]
fn multi_document_incremental_cache_reuse_and_noop_did_change() {
    let mut session = LspSession::new();
    let base_uri = "file:///base.ae";
    let mid_uri = "file:///mid.ae";
    let app_uri = "file:///app.ae";

    session.did_open(base_uri, 1, "pub fn base_val() -> i64 {\r\n    return 1;\r\n}\r\n");
    session.did_open(mid_uri, 1, "use base;\r\npub fn mid_val() -> i64 {\r\n    return 2;\r\n}\r\n");
    session.did_open(app_uri, 1, "use mid;\r\npub fn main() -> i64 {\r\n    return 0;\r\n}\r\n");

    session.register_import(mid_uri, base_uri).expect("mid -> base");
    session.register_import(app_uri, mid_uri).expect("app -> mid");

    let cancel = CancelToken::new();
    let _ = session.interface_fingerprint(base_uri, &cancel).expect("base fp");
    let mid_check_1 = session.check_with_cancel(mid_uri, &cancel).expect("mid check 1");
    let app_check_1 = session.check_with_cancel(app_uri, &cancel).expect("app check 1");
    assert_eq!(session.recompute_count(mid_uri, QueryKind::CheckFile), Some(1));
    assert_eq!(session.recompute_count(app_uri, QueryKind::CheckFile), Some(1));

    // Empty did_change preserves version update without invalidating interface fingerprint.
    let fp_before_noop = session.last_interface_fingerprint(base_uri);
    session
        .did_change(base_uri, 2, &[])
        .expect("empty did_change succeeds");
    assert_eq!(session.document_version(base_uri), Some(2));
    assert_eq!(session.last_interface_fingerprint(base_uri), fp_before_noop);

    // Private body edit in base.ae (1 -> 777) triggers early cutoff for mid.ae and app.ae.
    session
        .did_change(
            base_uri,
            3,
            &[TextDocumentContentChangeEvent::incremental(
                Range::new(Position::new(1, 11), Position::new(1, 12)),
                "777",
            )],
        )
        .expect("private body edit in base");

    let mid_check_2 = session.check_with_cancel(mid_uri, &cancel).expect("mid check 2");
    let app_check_2 = session.check_with_cancel(app_uri, &cancel).expect("app check 2");
    assert_eq!(mid_check_1.fingerprint, mid_check_2.fingerprint);
    assert_eq!(app_check_1.fingerprint, app_check_2.fingerprint);
    assert_eq!(session.recompute_count(mid_uri, QueryKind::CheckFile), Some(1));
    assert_eq!(session.recompute_count(app_uri, QueryKind::CheckFile), Some(1));

    // Empty document produces empty symbols and empty diagnostics cleanly.
    let empty_uri = "file:///empty.ae";
    session.did_open(empty_uri, 1, "");
    assert!(session.document_symbols(empty_uri, &cancel).expect("empty symbols").is_empty());
    assert!(session.diagnostics(empty_uri, &cancel).expect("empty diagnostics").is_empty());
}
