use std::collections::BTreeMap;
use std::io::Cursor;

use ae_lsp::{
    CancelToken, JsonValue, LspSession, read_lsp_message, write_lsp_message,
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

fn roundtrip_framed(session: &mut LspSession, req: &JsonValue, cancel: &CancelToken) -> JsonValue {
    let mut wire = Vec::new();
    write_lsp_message(&mut wire, &req.to_string()).expect("frame request");

    let mut req_cursor = Cursor::new(wire);
    let decoded_req_str = read_lsp_message(&mut req_cursor)
        .expect("read framed request")
        .expect("non-empty request");
    assert_eq!(read_lsp_message(&mut req_cursor).expect("eof"), None);

    let decoded_req = JsonValue::parse(&decoded_req_str).expect("parse request JSON");
    let resp = session.handle_request(&decoded_req, cancel);

    let mut resp_wire = Vec::new();
    write_lsp_message(&mut resp_wire, &resp.to_string()).expect("frame response");
    let mut resp_cursor = Cursor::new(resp_wire);
    let decoded_resp_str = read_lsp_message(&mut resp_cursor)
        .expect("read framed response")
        .expect("non-empty response");
    assert_eq!(read_lsp_message(&mut resp_cursor).expect("eof"), None);

    JsonValue::parse(&decoded_resp_str).expect("parse response JSON")
}

#[test]
fn multi_document_workspace_end_to_end_via_framed_requests() {
    let mut session = LspSession::new();
    let cancel = CancelToken::new();

    let math_uri = "file:///workspace/math.ae";
    let app_uri = "file:///workspace/app.ae";

    // CRLF + emoji comment + trailing whitespace to exercise position mapping & formatting.
    let math_src = concat!(
        "// 🚀 math helpers\r\n",
        "pub struct Vec2 {   \r\n",
        "    x: i64,\r\n",
        "    y: i64,\r\n",
        "}\r\n",
        "\r\n",
        "pub fn compute_sum(v: Vec2) -> i64 {\r\n",
        "    return v.x + v.y;\r\n",
        "}\r\n",
        "\r\n",
        "pub fn double_sum(v: Vec2) -> i64 {\r\n",
        "    return /* 😀 */ compute_sum(v) * 2;\r\n",
        "}\r\n",
    );
    let app_src = concat!(
        "fn run_app() -> i64 {\r\n",
        "    let pt = Vec2 { x: 3, y: 4 };\r\n",
        "    return /* 😀 */ compute_sum(pt);\r\n",
        "}\r\n",
    );

    session.did_open(math_uri, 1, math_src);
    session.did_open(app_uri, 1, app_src);
    session
        .register_import(app_uri, math_uri)
        .expect("register workspace import");

    // 1. initialize
    let init_resp = roundtrip_framed(
        &mut session,
        &rpc_request(1, "initialize", JsonValue::Object(BTreeMap::new())),
        &cancel,
    );
    let init_result = init_resp.get("result").expect("initialize result");
    assert_eq!(
        init_result
            .get("serverInfo")
            .and_then(|s| s.get("name"))
            .and_then(JsonValue::as_str),
        Some("ae-lsp")
    );
    assert_eq!(
        init_result
            .get("capabilities")
            .and_then(|c| c.get("documentFormattingProvider")),
        Some(&JsonValue::Bool(true))
    );

    // 2. textDocument/documentSymbol
    let doc_sym_resp = roundtrip_framed(
        &mut session,
        &rpc_request(2, "textDocument/documentSymbol", text_doc_params(math_uri)),
        &cancel,
    );
    let syms = doc_sym_resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("documentSymbol array");
    let sym_names: Vec<&str> = syms
        .iter()
        .filter_map(|s| s.get("name").and_then(JsonValue::as_str))
        .collect();
    assert!(sym_names.contains(&"Vec2"), "got: {sym_names:?}");
    assert!(sym_names.contains(&"compute_sum"), "got: {sym_names:?}");

    // 3. textDocument/hover on `compute_sum` in math.ae (line 6, col 10)
    let hover_resp = roundtrip_framed(
        &mut session,
        &rpc_request(3, "textDocument/hover", text_doc_pos_params(math_uri, 6, 10)),
        &cancel,
    );
    let hover_md = hover_resp
        .get("result")
        .and_then(|r| r.get("contents"))
        .and_then(|c| c.get("value"))
        .and_then(JsonValue::as_str)
        .expect("hover markdown");
    assert!(hover_md.contains("compute_sum"), "got: {hover_md}");

    // 4. textDocument/definition from math.ae line 11 (`    return /* 😀 */ compute_sum(v) * 2;`)
    // UTF-16 offset: `    return /* ` (14) + `😀` (2) + ` */ ` (4) = 20..31
    let def_resp = roundtrip_framed(
        &mut session,
        &rpc_request(
            4,
            "textDocument/definition",
            text_doc_pos_params(math_uri, 11, 22),
        ),
        &cancel,
    );
    let def_loc = def_resp.get("result").expect("definition result");
    assert_eq!(
        def_loc.get("uri").and_then(JsonValue::as_str),
        Some(math_uri)
    );
    assert_eq!(
        def_loc
            .get("range")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("line"))
            .and_then(JsonValue::as_u64),
        Some(6)
    );

    // 5. textDocument/references in math.ae (definition + call site)
    let mut ref_params = match text_doc_pos_params(math_uri, 6, 10) {
        JsonValue::Object(map) => map,
        _ => unreachable!(),
    };
    let mut ctx = BTreeMap::new();
    ctx.insert("includeDeclaration".to_owned(), JsonValue::Bool(true));
    ref_params.insert("context".to_owned(), JsonValue::Object(ctx));
    let refs_resp = roundtrip_framed(
        &mut session,
        &rpc_request(5, "textDocument/references", JsonValue::Object(ref_params)),
        &cancel,
    );
    let refs = refs_resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("references array");
    assert_eq!(refs.len(), 2, "got: {refs:?}");

    // 6. textDocument/completion on prefix `co` in math.ae (line 11, col 22)
    let comp_resp = roundtrip_framed(
        &mut session,
        &rpc_request(
            6,
            "textDocument/completion",
            text_doc_pos_params(math_uri, 11, 22),
        ),
        &cancel,
    );
    let comp_items = comp_resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("completion array");
    let comp_labels: Vec<&str> = comp_items
        .iter()
        .filter_map(|i| i.get("label").and_then(JsonValue::as_str))
        .collect();
    assert!(
        comp_labels.contains(&"compute_sum"),
        "got: {comp_labels:?}"
    );

    // 7. textDocument/prepareRename on `compute_sum` in app.ae (line 2, col 22)
    let prep_resp = roundtrip_framed(
        &mut session,
        &rpc_request(
            7,
            "textDocument/prepareRename",
            text_doc_pos_params(app_uri, 2, 22),
        ),
        &cancel,
    );
    let prep_range = prep_resp.get("result").expect("prepareRename range");
    assert_eq!(
        prep_range
            .get("start")
            .and_then(|s| s.get("character"))
            .and_then(JsonValue::as_u64),
        Some(20)
    );

    // 8. textDocument/rename within math.ae (definition + call site)
    let mut rename_params = match text_doc_pos_params(math_uri, 6, 10) {
        JsonValue::Object(map) => map,
        _ => unreachable!(),
    };
    rename_params.insert(
        "newName".to_owned(),
        JsonValue::String("sum_vec2".to_owned()),
    );
    let rename_resp = roundtrip_framed(
        &mut session,
        &rpc_request(8, "textDocument/rename", JsonValue::Object(rename_params)),
        &cancel,
    );
    let changes = rename_resp
        .get("result")
        .and_then(|r| r.get("changes"))
        .expect("workspace edit changes");
    let math_edits = changes
        .get(math_uri)
        .and_then(JsonValue::as_array)
        .expect("expected math.ae edits");
    assert_eq!(math_edits.len(), 2, "got: {math_edits:?}");

    // 9. textDocument/formatting on CRLF + trailing-whitespace math.ae
    let fmt_resp = roundtrip_framed(
        &mut session,
        &rpc_request(9, "textDocument/formatting", text_doc_params(math_uri)),
        &cancel,
    );
    let fmt_edits = fmt_resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("formatting edits");
    assert_eq!(fmt_edits.len(), 1);
    let new_text = fmt_edits[0]
        .get("newText")
        .and_then(JsonValue::as_str)
        .expect("formatted text");
    assert!(!new_text.contains("\r\n"));
    assert!(new_text.contains("pub struct Vec2 {\n"));
    assert!(new_text.ends_with('\n'));

    // 10. workspace/symbol across both open files (empty query lists all workspace symbols)
    let mut ws_params = BTreeMap::new();
    ws_params.insert("query".to_owned(), JsonValue::String(String::new()));
    let ws_resp = roundtrip_framed(
        &mut session,
        &rpc_request(10, "workspace/symbol", JsonValue::Object(ws_params)),
        &cancel,
    );
    let ws_syms = ws_resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("workspace/symbol array");
    assert!(
        ws_syms.iter().any(|s| {
            s.get("name").and_then(JsonValue::as_str) == Some("compute_sum")
                && s.get("location")
                    .and_then(|l| l.get("uri"))
                    .and_then(JsonValue::as_str)
                    == Some(math_uri)
        }),
        "expected compute_sum from math.ae in {ws_syms:?}"
    );
    assert!(
        ws_syms.iter().any(|s| {
            s.get("name").and_then(JsonValue::as_str) == Some("run_app")
                && s.get("location")
                    .and_then(|l| l.get("uri"))
                    .and_then(JsonValue::as_str)
                    == Some(app_uri)
        }),
        "expected run_app from app.ae in {ws_syms:?}"
    );

    // 11. shutdown
    let shutdown_resp = roundtrip_framed(
        &mut session,
        &rpc_request(11, "shutdown", JsonValue::Null),
        &cancel,
    );
    assert_eq!(shutdown_resp.get("result"), Some(&JsonValue::Null));
}
