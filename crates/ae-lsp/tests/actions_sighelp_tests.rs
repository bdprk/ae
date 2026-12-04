use std::collections::BTreeMap;

use ae_lsp::{CancelToken, JsonValue, LspSession, Position, format_document_text};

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

fn text_doc_pos_params(uri: &str, pos: Position) -> JsonValue {
    let mut td = BTreeMap::new();
    td.insert("uri".to_owned(), JsonValue::String(uri.to_owned()));
    let mut params = BTreeMap::new();
    params.insert("textDocument".to_owned(), JsonValue::Object(td));
    params.insert("position".to_owned(), pos.to_json());
    JsonValue::Object(params)
}

fn sample_source() -> &'static str {
    concat!(
        "pub struct Point {\n",
        "    x: i64,\n",
        "    y: i64,\n",
        "}\n",
        "impl Point {\n",
        "    fn scale(self, sx: i64, sy: i64) -> Point {\n",
        "        return self;\n",
        "    }\n",
        "}\n",
        "fn mul(lhs: i64, rhs: i64) -> i64 {\n",
        "    return lhs * rhs;\n",
        "}\n",
        "pub fn add3(a: i64, b: i64, c: i64) -> i64 {\n",
        "    return a + b + c;\n",
        "}\n",
        "fn caller(p: Point) -> i64 {\n",
        "    let v1 = add3(10, 20, 30);\n",
        "    let v2 = add3(mul(2, 3), 40, 50);\n",
        "    let v3 = add3(1, 2, 3);\n",
        "    let v4 = p.scale(2, 3);\n",
        "    let v5 = unknown_callee(1, 2);\n",
        "    return v1 + v2 + v3;\n",
        "}\n",
    )
}

#[test]
fn initialize_advertises_signature_help_and_code_action_capabilities() {
    let mut session = LspSession::new();
    let cancel = CancelToken::new();
    let req = rpc_request(1, "initialize", JsonValue::Object(BTreeMap::new()));
    let resp = session.handle_request(&req, &cancel);
    let caps = resp
        .get("result")
        .and_then(|r| r.get("capabilities"))
        .expect("capabilities");

    assert_eq!(
        caps.get("codeActionProvider").and_then(JsonValue::as_bool),
        Some(true)
    );
    let triggers = caps
        .get("signatureHelpProvider")
        .and_then(|s| s.get("triggerCharacters"))
        .and_then(JsonValue::as_array)
        .expect("triggerCharacters array");
    let trigger_strs: Vec<&str> = triggers.iter().filter_map(JsonValue::as_str).collect();
    assert_eq!(trigger_strs, vec!["(", ","]);
}

#[test]
fn signature_help_tracks_active_parameter_nested_calls_and_strings() {
    let mut session = LspSession::new();
    let uri = "file:///sighelp.ae";
    session.did_open(uri, 1, sample_source());
    let cancel = CancelToken::new();

    // Line 16: "    let v1 = add3(10, 20, 30);"
    // 0th param at col 18 (inside `10`)
    let res0 = session
        .handle_request(
            &rpc_request(
                10,
                "textDocument/signatureHelp",
                text_doc_pos_params(uri, Position::new(16, 18)),
            ),
            &cancel,
        )
        .get("result")
        .cloned()
        .expect("result");
    assert_eq!(
        res0.get("activeSignature").and_then(JsonValue::as_f64),
        Some(0.0)
    );
    assert_eq!(
        res0.get("activeParameter").and_then(JsonValue::as_f64),
        Some(0.0)
    );
    let sigs0 = res0
        .get("signatures")
        .and_then(JsonValue::as_array)
        .expect("signatures");
    assert_eq!(sigs0.len(), 1);
    assert_eq!(
        sigs0[0].get("label").and_then(JsonValue::as_str),
        Some("pub fn add3(a: i64, b: i64, c: i64) -> i64")
    );
    let params0: Vec<&str> = sigs0[0]
        .get("parameters")
        .and_then(JsonValue::as_array)
        .expect("parameters")
        .iter()
        .filter_map(|p| p.get("label").and_then(JsonValue::as_str))
        .collect();
    assert_eq!(params0, vec!["a: i64", "b: i64", "c: i64"]);

    // 1st param at col 22 (inside `20`)
    let res1 = session
        .signature_help_json(uri, Position::new(16, 22), &cancel)
        .expect("sighelp 1");
    assert_eq!(
        res1.get("activeParameter").and_then(JsonValue::as_f64),
        Some(1.0)
    );

    // 2nd param at col 26 (inside `30`)
    let res2 = session
        .signature_help_json(uri, Position::new(16, 26), &cancel)
        .expect("sighelp 2");
    assert_eq!(
        res2.get("activeParameter").and_then(JsonValue::as_f64),
        Some(2.0)
    );

    // Line 17: "    let v2 = add3(mul(2, 3), 40, 50);"
    // Inside nested `mul(2, 3)` at col 25 -> resolves `mul` at activeParameter 1
    let nested_inner = session
        .signature_help_json(uri, Position::new(17, 25), &cancel)
        .expect("nested inner");
    assert_eq!(
        nested_inner.get("activeParameter").and_then(JsonValue::as_f64),
        Some(1.0)
    );
    assert_eq!(
        nested_inner
            .get("signatures")
            .and_then(JsonValue::as_array)
            .and_then(|a| a.first())
            .and_then(|s| s.get("label"))
            .and_then(JsonValue::as_str),
        Some("fn mul(lhs: i64, rhs: i64) -> i64")
    );

    // After nested `mul(2, 3), ` at col 29 -> resolves `add3` at activeParameter 1
    let nested_outer = session
        .signature_help_json(uri, Position::new(17, 29), &cancel)
        .expect("nested outer");
    assert_eq!(
        nested_outer.get("activeParameter").and_then(JsonValue::as_f64),
        Some(1.0)
    );
    assert_eq!(
        nested_outer
            .get("signatures")
            .and_then(JsonValue::as_array)
            .and_then(|a| a.first())
            .and_then(|s| s.get("label"))
            .and_then(JsonValue::as_str),
        Some("pub fn add3(a: i64, b: i64, c: i64) -> i64")
    );

    // Line 19: "    let v4 = p.scale(2, 3);" -> method call skips `self` in parameters
    let method_res = session
        .signature_help_json(uri, Position::new(19, 24), &cancel)
        .expect("method sighelp");
    assert_eq!(
        method_res.get("activeParameter").and_then(JsonValue::as_f64),
        Some(1.0)
    );
    let method_params: Vec<&str> = method_res
        .get("signatures")
        .and_then(JsonValue::as_array)
        .and_then(|a| a.first())
        .and_then(|s| s.get("parameters"))
        .and_then(JsonValue::as_array)
        .expect("method params")
        .iter()
        .filter_map(|p| p.get("label").and_then(JsonValue::as_str))
        .collect();
    assert_eq!(method_params, vec!["sx: i64", "sy: i64"]);

    // Line 20: "    let v5 = unknown_callee(1, 2);" -> null
    let unknown_res = session
        .signature_help_json(uri, Position::new(20, 29), &cancel)
        .expect("unknown callee");
    assert_eq!(unknown_res, JsonValue::Null);

    // Outside any call (line 0) -> null
    let outside_res = session
        .signature_help_json(uri, Position::new(0, 4), &cancel)
        .expect("outside call");
    assert_eq!(outside_res, JsonValue::Null);
}

#[test]
fn signature_help_ignores_commas_and_parens_inside_strings() {
    let mut session = LspSession::new();
    let uri = "file:///sighelp_strings.ae";
    let src = concat!(
        "fn log3(tag: str, msg: str, code: i64) {}\n",
        "fn main() {\n",
        "    log3(\"a, (b)\", \"c\\\"d, e\", 42);\n",
        "}\n",
    );
    session.did_open(uri, 1, src);
    let cancel = CancelToken::new();

    // Line 2: `    log3("a, (b)", "c\"d, e", 42);`
    // Cursor at `42` (col 30) -> should be 2nd parameter (index 2), ignoring commas/parens in strings.
    let res = session
        .signature_help_json(uri, Position::new(2, 30), &cancel)
        .expect("sighelp with strings");
    assert_eq!(
        res.get("activeParameter").and_then(JsonValue::as_f64),
        Some(2.0)
    );
}

#[test]
fn code_action_offers_format_document_for_dirty_and_empty_for_clean() {
    let mut session = LspSession::new();
    let cancel = CancelToken::new();

    let dirty_uri = "file:///dirty.ae";
    let dirty_text = "fn main() -> i64 {   \r\n    return 0;  \r\n}";
    session.did_open(dirty_uri, 1, dirty_text);

    let dirty_resp = session.handle_request(
        &rpc_request(20, "textDocument/codeAction", text_doc_params(dirty_uri)),
        &cancel,
    );
    let actions = dirty_resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("codeAction array");
    assert_eq!(actions.len(), 1);
    assert_eq!(
        actions[0].get("title").and_then(JsonValue::as_str),
        Some("Format document")
    );
    assert_eq!(
        actions[0].get("kind").and_then(JsonValue::as_str),
        Some("source.formatDocument")
    );
    let edits = actions[0]
        .get("edit")
        .and_then(|e| e.get("changes"))
        .and_then(|c| c.get(dirty_uri))
        .and_then(JsonValue::as_array)
        .expect("workspace edit changes");
    assert_eq!(edits.len(), 1);
    assert_eq!(
        edits[0].get("newText").and_then(JsonValue::as_str),
        Some(format_document_text(dirty_text).as_str())
    );

    let clean_uri = "file:///clean.ae";
    let clean_text = "fn main() -> i64 {\n    return 0;\n}\n";
    session.did_open(clean_uri, 1, clean_text);
    let clean_resp = session.handle_request(
        &rpc_request(21, "textDocument/codeAction", text_doc_params(clean_uri)),
        &cancel,
    );
    let clean_actions = clean_resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("clean codeAction array");
    assert!(clean_actions.is_empty());
}
