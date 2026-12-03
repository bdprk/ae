use ae_lsp::{CancelToken, JsonValue, LspSession, Position};

fn crlf_emoji_source() -> &'static str {
    concat!(
        "// 🚀 helper comment should not be renamed\r\n",
        "struct Point {\r\n",
        "    x: i64,\r\n",
        "    y: i64,\r\n",
        "}\r\n",
        "\r\n",
        "fn helper(pt: Point) -> i64 {\r\n",
        "    let msg = \"helper in string\";\r\n",
        "    return pt.x + pt.y;\r\n",
        "}\r\n",
        "\r\n",
        "fn main() -> i64 {\r\n",
        "    let val = \"🚀\";\r\n",
        "    let num = 42;\r\n",
        "    let p = Point { x: 1, y: 2 };\r\n",
        "    // 😀 padding before call\r\n",
        "    let out = /* 😀 */ helper(p);\r\n",
        "    return out;\r\n",
        "}\r\n",
    )
}

#[test]
fn prepare_rename_valid_symbol_vs_whitespace_literal_keyword_and_comment() {
    let mut session = LspSession::new();
    let uri = "file:///prepare_rename.ae";
    session.did_open(uri, 1, crlf_emoji_source());
    let cancel = CancelToken::new();

    // Line 6: `fn helper(pt: Point) -> i64 {` -> `helper` is at cols 3..9
    let valid = session
        .prepare_rename_json(uri, Position::new(6, 5), &cancel)
        .expect("prepareRename on `helper` succeeds");
    assert_eq!(
        valid.get("start").and_then(|s| s.get("line")).and_then(JsonValue::as_u64),
        Some(6)
    );
    assert_eq!(
        valid.get("start").and_then(|s| s.get("character")).and_then(JsonValue::as_u64),
        Some(3)
    );
    assert_eq!(
        valid.get("end").and_then(|e| e.get("character")).and_then(JsonValue::as_u64),
        Some(9)
    );

    // Line 16: `    let out = /* 😀 */ helper(p);`
    // UTF-16 offset: `    let out = /* ` (17) + `😀` (2) + ` */ ` (4) = 23..29
    let call_site = session
        .prepare_rename_json(uri, Position::new(16, 24), &cancel)
        .expect("prepareRename on call site succeeds");
    assert_eq!(
        call_site.get("start").and_then(|s| s.get("line")).and_then(JsonValue::as_u64),
        Some(16)
    );
    assert_eq!(
        call_site.get("start").and_then(|s| s.get("character")).and_then(JsonValue::as_u64),
        Some(23)
    );
    assert_eq!(
        call_site.get("end").and_then(|e| e.get("character")).and_then(JsonValue::as_u64),
        Some(29)
    );

    // Whitespace (line 6 col 2 is space)
    let ws = session
        .prepare_rename_json(uri, Position::new(6, 2), &cancel)
        .expect("whitespace query succeeds");
    assert_eq!(ws, JsonValue::Null);

    // Numeric literal `42` on line 13: `    let num = 42;` (col 14)
    let num_lit = session
        .prepare_rename_json(uri, Position::new(13, 14), &cancel)
        .expect("numeric literal query succeeds");
    assert_eq!(num_lit, JsonValue::Null);

    // Keyword `fn` on line 6 col 0
    let keyword = session
        .prepare_rename_json(uri, Position::new(6, 0), &cancel)
        .expect("keyword query succeeds");
    assert_eq!(keyword, JsonValue::Null);

    // Comment `helper` on line 0: `// 🚀 helper comment...` (col 6)
    let comment = session
        .prepare_rename_json(uri, Position::new(0, 7), &cancel)
        .expect("comment query succeeds");
    assert_eq!(comment, JsonValue::Null);

    // String literal `"helper in string"` on line 7 col 16
    let string_lit = session
        .prepare_rename_json(uri, Position::new(7, 16), &cancel)
        .expect("string literal query succeeds");
    assert_eq!(string_lit, JsonValue::Null);
}

#[test]
fn rename_produces_workspace_edit_with_crlf_and_surrogates_and_rejects_invalid_names() {
    let mut session = LspSession::new();
    let uri = "file:///rename_test.ae";
    session.did_open(uri, 1, crlf_emoji_source());
    let cancel = CancelToken::new();

    // Rename `helper` -> `compute_sum` from call site on line 16 (after `/* 😀 */ `)
    let edit = session
        .rename_json(uri, Position::new(16, 24), "compute_sum", &cancel)
        .expect("rename succeeds");
    let edits = edit
        .get("changes")
        .and_then(|c| c.get(uri))
        .and_then(JsonValue::as_array)
        .expect("changes[uri] array");

    // Only the declaration (line 6) and call site (line 16) should be edited; comment & string ignored.
    assert_eq!(edits.len(), 2, "got edits: {edit}");

    assert_eq!(
        edits[0].get("range").and_then(|r| r.get("start")).and_then(|s| s.get("line")).and_then(JsonValue::as_u64),
        Some(6)
    );
    assert_eq!(
        edits[0].get("range").and_then(|r| r.get("start")).and_then(|s| s.get("character")).and_then(JsonValue::as_u64),
        Some(3)
    );
    assert_eq!(
        edits[0].get("range").and_then(|r| r.get("end")).and_then(|e| e.get("character")).and_then(JsonValue::as_u64),
        Some(9)
    );
    assert_eq!(
        edits[0].get("newText").and_then(JsonValue::as_str),
        Some("compute_sum")
    );

    assert_eq!(
        edits[1].get("range").and_then(|r| r.get("start")).and_then(|s| s.get("line")).and_then(JsonValue::as_u64),
        Some(16)
    );
    assert_eq!(
        edits[1].get("range").and_then(|r| r.get("start")).and_then(|s| s.get("character")).and_then(JsonValue::as_u64),
        Some(23)
    );
    assert_eq!(
        edits[1].get("range").and_then(|r| r.get("end")).and_then(|e| e.get("character")).and_then(JsonValue::as_u64),
        Some(29)
    );
    assert_eq!(
        edits[1].get("newText").and_then(JsonValue::as_str),
        Some("compute_sum")
    );

    // Invalid names rejected via JSON-RPC with -32602
    for bad_name in ["", "123bad", "foo-bar", "fn", "struct", "return", "true"] {
        let req_str = format!(
            r#"{{"jsonrpc":"2.0","id":99,"method":"textDocument/rename","params":{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":6,"character":4}},"newName":"{bad_name}"}}}}"#
        );
        let req = JsonValue::parse(&req_str).expect("valid json");
        let resp = session.handle_request(&req, &cancel);
        assert_eq!(
            resp.get("error")
                .and_then(|e| e.get("code"))
                .and_then(JsonValue::as_i64),
            Some(-32602),
            "expected -32602 for bad newName `{bad_name}`, got {resp}"
        );
    }
}

#[test]
fn workspace_symbol_searches_multiple_docs_filters_and_sorts_deterministically() {
    let mut session = LspSession::new();
    let cancel = CancelToken::new();

    session.did_open(
        "file:///b_math.ae",
        1,
        "struct Vec2 {\n    x: i64,\n    y: i64,\n}\nfn vec_add() -> i64 { return 1; }\n",
    );
    session.did_open(
        "file:///a_render.ae",
        1,
        "trait Drawable {\n    fn draw_vec() -> i64;\n}\nenum Color {\n    Red,\n    Green,\n}\n",
    );

    // Substring filter (case-insensitive `VEC`)
    let vec_syms = session
        .workspace_symbols_json("VEC", &cancel)
        .expect("workspace/symbol query succeeds");
    let vec_arr = vec_syms.as_array().expect("SymbolInformation[]");
    let vec_names: Vec<(&str, &str)> = vec_arr
        .iter()
        .map(|item| {
            let name = item.get("name").and_then(JsonValue::as_str).expect("name");
            let uri = item
                .get("location")
                .and_then(|l| l.get("uri"))
                .and_then(JsonValue::as_str)
                .expect("location.uri");
            (name, uri)
        })
        .collect();
    assert_eq!(
        vec_names,
        vec![
            ("Vec2", "file:///b_math.ae"),
            ("draw_vec", "file:///a_render.ae"),
            ("vec_add", "file:///b_math.ae"),
        ]
    );

    // Empty query returns all symbols sorted deterministically by name, then uri
    let all_syms = session
        .workspace_symbols_json("", &cancel)
        .expect("empty workspace/symbol query succeeds");
    let all_arr = all_syms.as_array().expect("SymbolInformation[]");
    let all_names: Vec<&str> = all_arr
        .iter()
        .filter_map(|item| item.get("name").and_then(JsonValue::as_str))
        .collect();
    assert_eq!(
        all_names,
        vec![
            "Color",
            "Drawable",
            "Green",
            "Red",
            "Vec2",
            "draw_vec",
            "vec_add",
            "x",
            "y",
        ]
    );

    // Verify SymbolInformation shape (`name`, `kind`, `location: { uri, range }`)
    for item in all_arr {
        assert!(item.get("name").and_then(JsonValue::as_str).is_some());
        assert!(item.get("kind").and_then(JsonValue::as_u64).is_some());
        let loc = item.get("location").expect("location");
        assert!(loc.get("uri").and_then(JsonValue::as_str).is_some());
        let range = loc.get("range").expect("location.range");
        assert!(range.get("start").is_some());
        assert!(range.get("end").is_some());
    }
}

#[test]
fn unified_json_rpc_router_dispatches_prepare_rename_rename_and_workspace_symbol() {
    let mut session = LspSession::new();
    let uri = "file:///router_refactor.ae";
    session.did_open(uri, 1, crlf_emoji_source());
    let cancel = CancelToken::new();

    // 1. textDocument/prepareRename
    let prep_req = JsonValue::parse(
        r#"{"jsonrpc":"2.0","id":1,"method":"textDocument/prepareRename","params":{"textDocument":{"uri":"file:///router_refactor.ae"},"position":{"line":1,"character":8}}}"#,
    )
    .expect("valid json");
    let prep_resp = session.handle_request(&prep_req, &cancel);
    assert_eq!(prep_resp.get("id").and_then(JsonValue::as_u64), Some(1));
    assert_eq!(
        prep_resp
            .get("result")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("line"))
            .and_then(JsonValue::as_u64),
        Some(1)
    );
    assert_eq!(
        prep_resp
            .get("result")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("character"))
            .and_then(JsonValue::as_u64),
        Some(7)
    );

    // 2. textDocument/rename
    let rename_req = JsonValue::parse(
        r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/rename","params":{"textDocument":{"uri":"file:///router_refactor.ae"},"position":{"line":1,"character":8},"newName":"Coord"}}"#,
    )
    .expect("valid json");
    let rename_resp = session.handle_request(&rename_req, &cancel);
    assert_eq!(rename_resp.get("id").and_then(JsonValue::as_u64), Some(2));
    let rename_edits = rename_resp
        .get("result")
        .and_then(|r| r.get("changes"))
        .and_then(|c| c.get(uri))
        .and_then(JsonValue::as_array)
        .expect("changes array");
    // `Point` appears at line 1 (struct), line 6 (param), line 13 (struct literal)
    assert_eq!(rename_edits.len(), 3, "got: {rename_resp}");

    // 3. workspace/symbol
    let ws_req = JsonValue::parse(
        r#"{"jsonrpc":"2.0","id":3,"method":"workspace/symbol","params":{"query":"Point"}}"#,
    )
    .expect("valid json");
    let ws_resp = session.handle_request(&ws_req, &cancel);
    assert_eq!(ws_resp.get("id").and_then(JsonValue::as_u64), Some(3));
    let ws_arr = ws_resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("workspace/symbol result array");
    assert_eq!(ws_arr.len(), 1);
    assert_eq!(
        ws_arr[0].get("name").and_then(JsonValue::as_str),
        Some("Point")
    );

    // 4. Invalid params.query type -> -32602
    let bad_ws_req = JsonValue::parse(
        r#"{"jsonrpc":"2.0","id":4,"method":"workspace/symbol","params":{"query":123}}"#,
    )
    .expect("valid json");
    let bad_ws_resp = session.handle_request(&bad_ws_req, &cancel);
    assert_eq!(
        bad_ws_resp
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32602)
    );
}
