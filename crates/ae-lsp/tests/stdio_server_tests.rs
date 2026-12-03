use std::collections::BTreeMap;
use std::io::Cursor;

use ae_lsp::{JsonValue, ServerStats, read_lsp_message, serve_stdio, write_lsp_message};

fn rpc_request(id: i64, method: &str, params: JsonValue) -> JsonValue {
    let mut obj = BTreeMap::new();
    obj.insert("jsonrpc".to_owned(), JsonValue::String("2.0".to_owned()));
    #[allow(clippy::cast_precision_loss)]
    obj.insert("id".to_owned(), JsonValue::Number(id as f64));
    obj.insert("method".to_owned(), JsonValue::String(method.to_owned()));
    obj.insert("params".to_owned(), params);
    JsonValue::Object(obj)
}

fn rpc_notification(method: &str, params: Option<JsonValue>) -> JsonValue {
    let mut obj = BTreeMap::new();
    obj.insert("jsonrpc".to_owned(), JsonValue::String("2.0".to_owned()));
    obj.insert("method".to_owned(), JsonValue::String(method.to_owned()));
    if let Some(p) = params {
        obj.insert("params".to_owned(), p);
    }
    JsonValue::Object(obj)
}

fn empty_obj() -> JsonValue {
    JsonValue::Object(BTreeMap::new())
}

fn text_doc_pos_params(uri: &str, line: u32, character: u32) -> JsonValue {
    let mut td = BTreeMap::new();
    td.insert("uri".to_owned(), JsonValue::String(uri.to_owned()));

    let mut pos = BTreeMap::new();
    pos.insert("line".to_owned(), JsonValue::Number(f64::from(line)));
    pos.insert(
        "character".to_owned(),
        JsonValue::Number(f64::from(character)),
    );

    let mut params = BTreeMap::new();
    params.insert("textDocument".to_owned(), JsonValue::Object(td));
    params.insert("position".to_owned(), JsonValue::Object(pos));
    JsonValue::Object(params)
}

fn text_doc_only_params(uri: &str) -> JsonValue {
    let mut td = BTreeMap::new();
    td.insert("uri".to_owned(), JsonValue::String(uri.to_owned()));
    let mut params = BTreeMap::new();
    params.insert("textDocument".to_owned(), JsonValue::Object(td));
    JsonValue::Object(params)
}

fn did_open_params(uri: &str, version: i64, text: &str) -> JsonValue {
    let mut td = BTreeMap::new();
    td.insert("uri".to_owned(), JsonValue::String(uri.to_owned()));
    td.insert("languageId".to_owned(), JsonValue::String("ae".to_owned()));
    #[allow(clippy::cast_precision_loss)]
    td.insert("version".to_owned(), JsonValue::Number(version as f64));
    td.insert("text".to_owned(), JsonValue::String(text.to_owned()));

    let mut params = BTreeMap::new();
    params.insert("textDocument".to_owned(), JsonValue::Object(td));
    JsonValue::Object(params)
}

fn did_change_full_params(uri: &str, version: i64, text: &str) -> JsonValue {
    let mut td = BTreeMap::new();
    td.insert("uri".to_owned(), JsonValue::String(uri.to_owned()));
    #[allow(clippy::cast_precision_loss)]
    td.insert("version".to_owned(), JsonValue::Number(version as f64));

    let mut change = BTreeMap::new();
    change.insert("text".to_owned(), JsonValue::String(text.to_owned()));

    let mut params = BTreeMap::new();
    params.insert("textDocument".to_owned(), JsonValue::Object(td));
    params.insert(
        "contentChanges".to_owned(),
        JsonValue::Array(vec![JsonValue::Object(change)]),
    );
    JsonValue::Object(params)
}

fn push_frame(wire: &mut Vec<u8>, value: &JsonValue) {
    write_lsp_message(wire, &value.serialize()).expect("write frame");
}

fn read_all_frames(wire: &[u8]) -> Vec<JsonValue> {
    let mut cursor = Cursor::new(wire);
    let mut out = Vec::new();
    while let Some(body) = read_lsp_message(&mut cursor).expect("read output frame") {
        out.push(JsonValue::parse(&body).expect("valid JSON output"));
    }
    out
}

#[test]
fn full_multi_turn_editor_session_over_stdio_framing() {
    let uri = "file:///session.ae";
    let initial_src = concat!(
        "struct Point {\n",
        "    x: i64,\n",
        "    y: i64,\n",
        "}\n",
        "\n",
        "fn helper(p: Point) -> i64 {\n",
        "    return p.x + p.y;\n",
        "}\n",
        "\n",
        "fn entry() -> i64 {\n",
        "    let pt = Point { x: 1, y: 2 };\n",
        "    return helper(pt);\n",
        "}\n",
    );
    let broken_src = "fn broken( {\n";
    let fixed_src = "fn fixed() -> i64 {\n    return 42;\n}\n";

    let mut input = Vec::new();
    // 1. initialize -> resp[0]
    push_frame(&mut input, &rpc_request(1, "initialize", empty_obj()));
    // 2. initialized (no-op)
    push_frame(
        &mut input,
        &rpc_notification("initialized", Some(empty_obj())),
    );
    // 3. didOpen -> publishDiagnostics notif resp[1]
    push_frame(
        &mut input,
        &rpc_notification(
            "textDocument/didOpen",
            Some(did_open_params(uri, 1, initial_src)),
        ),
    );
    // 4. documentSymbol -> resp[2]
    push_frame(
        &mut input,
        &rpc_request(2, "textDocument/documentSymbol", text_doc_only_params(uri)),
    );
    // 5. hover on `Point` in `fn helper(p: Point)` (line 5, col 14) -> resp[3]
    push_frame(
        &mut input,
        &rpc_request(3, "textDocument/hover", text_doc_pos_params(uri, 5, 14)),
    );
    // 6. definition on `helper` in `return helper(pt);` (line 11, col 12) -> resp[4]
    push_frame(
        &mut input,
        &rpc_request(
            4,
            "textDocument/definition",
            text_doc_pos_params(uri, 11, 12),
        ),
    );
    // 7. references on `helper` (line 5, col 4) -> resp[5]
    let mut ref_params = match text_doc_pos_params(uri, 5, 4) {
        JsonValue::Object(m) => m,
        _ => unreachable!(),
    };
    let mut ctx = BTreeMap::new();
    ctx.insert("includeDeclaration".to_owned(), JsonValue::Bool(true));
    ref_params.insert("context".to_owned(), JsonValue::Object(ctx));
    push_frame(
        &mut input,
        &rpc_request(5, "textDocument/references", JsonValue::Object(ref_params)),
    );
    // 8. completion at `helper` prefix (line 11, col 14) -> resp[6]
    push_frame(
        &mut input,
        &rpc_request(
            6,
            "textDocument/completion",
            text_doc_pos_params(uri, 11, 14),
        ),
    );
    // 9. prepareRename on `helper` (line 5, col 4) -> resp[7]
    push_frame(
        &mut input,
        &rpc_request(
            7,
            "textDocument/prepareRename",
            text_doc_pos_params(uri, 5, 4),
        ),
    );
    // 10. rename `helper` -> `compute` -> resp[8]
    let mut rename_params = match text_doc_pos_params(uri, 5, 4) {
        JsonValue::Object(m) => m,
        _ => unreachable!(),
    };
    rename_params.insert(
        "newName".to_owned(),
        JsonValue::String("compute".to_owned()),
    );
    push_frame(
        &mut input,
        &rpc_request(8, "textDocument/rename", JsonValue::Object(rename_params)),
    );
    // 11. formatting -> resp[9]
    push_frame(
        &mut input,
        &rpc_request(9, "textDocument/formatting", text_doc_only_params(uri)),
    );
    // 12. workspace/symbol -> resp[10]
    let mut ws_params = BTreeMap::new();
    ws_params.insert("query".to_owned(), JsonValue::String("helper".to_owned()));
    push_frame(
        &mut input,
        &rpc_request(10, "workspace/symbol", JsonValue::Object(ws_params)),
    );
    // 13. didChange to broken syntax -> publishDiagnostics notif resp[11]
    push_frame(
        &mut input,
        &rpc_notification(
            "textDocument/didChange",
            Some(did_change_full_params(uri, 2, broken_src)),
        ),
    );
    // 14. didChange back to valid syntax -> publishDiagnostics notif resp[12]
    push_frame(
        &mut input,
        &rpc_notification(
            "textDocument/didChange",
            Some(did_change_full_params(uri, 3, fixed_src)),
        ),
    );
    // 15. didClose -> empty publishDiagnostics notif resp[13]
    push_frame(
        &mut input,
        &rpc_notification("textDocument/didClose", Some(text_doc_only_params(uri))),
    );
    // 16. unknown method -> -32601 resp[14]
    push_frame(&mut input, &rpc_request(11, "custom/unknown", empty_obj()));
    // 17. shutdown -> resp[15]
    push_frame(&mut input, &rpc_request(12, "shutdown", empty_obj()));
    // 18. exit -> stops loop
    push_frame(&mut input, &rpc_notification("exit", None));
    // 19. trailing request after exit (must be ignored)
    push_frame(&mut input, &rpc_request(99, "initialize", empty_obj()));

    let mut reader = Cursor::new(input);
    let mut output = Vec::new();
    let stats = serve_stdio(&mut reader, &mut output).expect("serve_stdio succeeds");

    assert_eq!(
        stats,
        ServerStats {
            messages_read: 18,
            requests_handled: 12,
            notifications_handled: 6,
            parse_errors: 0,
            diagnostics_published: 4,
            shutdown_received: true,
            exited_cleanly: true,
        }
    );

    let frames = read_all_frames(&output);
    assert_eq!(frames.len(), 16);

    // resp[0]: initialize
    assert_eq!(frames[0].get("id").and_then(JsonValue::as_i64), Some(1));
    assert!(
        frames[0]
            .get("result")
            .and_then(|r| r.get("capabilities"))
            .is_some()
    );

    // resp[1]: publishDiagnostics after didOpen (clean)
    assert_eq!(
        frames[1].get("method").and_then(JsonValue::as_str),
        Some("textDocument/publishDiagnostics")
    );
    let open_diags = frames[1]
        .get("params")
        .and_then(|p| p.get("diagnostics"))
        .and_then(JsonValue::as_array)
        .expect("diagnostics array");
    assert!(open_diags.is_empty(), "unexpected diagnostics: {open_diags:?}");

    // resp[2]: documentSymbol (Point, helper, main)
    assert_eq!(frames[2].get("id").and_then(JsonValue::as_i64), Some(2));
    assert_eq!(
        frames[2]
            .get("result")
            .and_then(JsonValue::as_array)
            .map(<[JsonValue]>::len),
        Some(3)
    );

    // resp[3]: hover on Point
    assert_eq!(frames[3].get("id").and_then(JsonValue::as_i64), Some(3));
    let hover_md = frames[3]
        .get("result")
        .and_then(|r| r.get("contents"))
        .and_then(|c| c.get("value"))
        .and_then(JsonValue::as_str)
        .expect("hover markdown");
    assert!(hover_md.contains("struct Point"), "got: {hover_md}");

    // resp[4]: definition of helper
    assert_eq!(frames[4].get("id").and_then(JsonValue::as_i64), Some(4));
    assert_eq!(
        frames[4]
            .get("result")
            .and_then(|r| r.get("range"))
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("line"))
            .and_then(JsonValue::as_u64),
        Some(5)
    );

    // resp[5]: references of helper (decl + call = 2)
    assert_eq!(frames[5].get("id").and_then(JsonValue::as_i64), Some(5));
    assert_eq!(
        frames[5]
            .get("result")
            .and_then(JsonValue::as_array)
            .map(<[JsonValue]>::len),
        Some(2)
    );

    // resp[6]: completion
    assert_eq!(frames[6].get("id").and_then(JsonValue::as_i64), Some(6));
    assert!(
        !frames[6]
            .get("result")
            .and_then(JsonValue::as_array)
            .expect("completion array")
            .is_empty()
    );

    // resp[7]: prepareRename
    assert_eq!(frames[7].get("id").and_then(JsonValue::as_i64), Some(7));
    assert!(frames[7].get("result").and_then(|r| r.get("start")).is_some());

    // resp[8]: rename
    assert_eq!(frames[8].get("id").and_then(JsonValue::as_i64), Some(8));
    assert_eq!(
        frames[8]
            .get("result")
            .and_then(|r| r.get("changes"))
            .and_then(|c| c.get(uri))
            .and_then(JsonValue::as_array)
            .map(<[JsonValue]>::len),
        Some(2)
    );

    // resp[9]: formatting
    assert_eq!(frames[9].get("id").and_then(JsonValue::as_i64), Some(9));
    assert!(frames[9].get("result").and_then(JsonValue::as_array).is_some());

    // resp[10]: workspace/symbol
    assert_eq!(frames[10].get("id").and_then(JsonValue::as_i64), Some(10));
    assert_eq!(
        frames[10]
            .get("result")
            .and_then(JsonValue::as_array)
            .map(<[JsonValue]>::len),
        Some(1)
    );

    // resp[11]: publishDiagnostics after broken didChange (non-empty)
    assert_eq!(
        frames[11].get("method").and_then(JsonValue::as_str),
        Some("textDocument/publishDiagnostics")
    );
    assert!(
        !frames[11]
            .get("params")
            .and_then(|p| p.get("diagnostics"))
            .and_then(JsonValue::as_array)
            .expect("diagnostics array")
            .is_empty()
    );

    // resp[12]: publishDiagnostics after fixed didChange (empty)
    assert_eq!(
        frames[12]
            .get("params")
            .and_then(|p| p.get("diagnostics"))
            .and_then(JsonValue::as_array)
            .map(<[JsonValue]>::len),
        Some(0)
    );

    // resp[13]: publishDiagnostics after didClose (empty)
    assert_eq!(
        frames[13].get("method").and_then(JsonValue::as_str),
        Some("textDocument/publishDiagnostics")
    );
    assert_eq!(
        frames[13]
            .get("params")
            .and_then(|p| p.get("diagnostics"))
            .and_then(JsonValue::as_array)
            .map(<[JsonValue]>::len),
        Some(0)
    );

    // resp[14]: unknown method -> -32601
    assert_eq!(frames[14].get("id").and_then(JsonValue::as_i64), Some(11));
    assert_eq!(
        frames[14]
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32601)
    );

    // resp[15]: shutdown -> result: null
    assert_eq!(frames[15].get("id").and_then(JsonValue::as_i64), Some(12));
    assert_eq!(frames[15].get("result"), Some(&JsonValue::Null));
}

#[test]
fn recovers_from_parse_error_and_invalid_request_then_continues() {
    let mut input = Vec::new();
    // Malformed JSON -> -32700
    write_lsp_message(&mut input, "{not valid json").expect("write malformed");
    // Non-object JSON -> -32600
    write_lsp_message(&mut input, "[1, 2, 3]").expect("write array");
    // Valid initialize + shutdown + exit
    push_frame(&mut input, &rpc_request(1, "initialize", empty_obj()));
    push_frame(&mut input, &rpc_request(2, "shutdown", empty_obj()));
    push_frame(&mut input, &rpc_notification("exit", None));

    let mut reader = Cursor::new(input);
    let mut output = Vec::new();
    let stats = serve_stdio(&mut reader, &mut output).expect("serve_stdio recovers");

    assert_eq!(stats.messages_read, 5);
    assert_eq!(stats.parse_errors, 1);
    assert_eq!(stats.requests_handled, 2);
    assert_eq!(stats.notifications_handled, 1);
    assert!(stats.shutdown_received);
    assert!(stats.exited_cleanly);

    let frames = read_all_frames(&output);
    assert_eq!(frames.len(), 4);

    assert_eq!(frames[0].get("id"), Some(&JsonValue::Null));
    assert_eq!(
        frames[0]
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32700)
    );

    assert_eq!(frames[1].get("id"), Some(&JsonValue::Null));
    assert_eq!(
        frames[1]
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32600)
    );

    assert_eq!(frames[2].get("id").and_then(JsonValue::as_i64), Some(1));
    assert!(frames[2].get("result").is_some());

    assert_eq!(frames[3].get("id").and_then(JsonValue::as_i64), Some(2));
    assert_eq!(frames[3].get("result"), Some(&JsonValue::Null));
}

#[test]
fn clean_eof_without_exit_terminates_without_error() {
    let mut input = Vec::new();
    push_frame(&mut input, &rpc_request(1, "initialize", empty_obj()));

    let mut reader = Cursor::new(input);
    let mut output = Vec::new();
    let stats = serve_stdio(&mut reader, &mut output).expect("clean EOF");

    assert_eq!(stats.messages_read, 1);
    assert_eq!(stats.requests_handled, 1);
    assert!(!stats.exited_cleanly);

    let frames = read_all_frames(&output);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].get("id").and_then(JsonValue::as_i64), Some(1));
}
