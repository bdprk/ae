use ae_lsp::{CancelToken, JsonValue, LspSession, Position, Range};

fn sample_crlf_source() -> &'static str {
    concat!(
        "// 😀中文 helper Point\r\n",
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
        "/* 🚀 Point */ pub fn helper(p: Point) -> i64 {\r\n",
        "    let c = Color::Rgb(1, 2, 3);\r\n",
        "    let d = p.draw();\r\n",
        "    return p.x + d;\r\n",
        "}\r\n",
        "fn main() -> i64 {\r\n",
        "    let pt = Point { x: 1, y: 2 };\r\n",
        "    let u = unknown_ident;\r\n",
        "    return helper(pt);\r\n",
        "}\r\n",
    )
}

#[test]
fn references_include_and_exclude_declaration_with_crlf_and_surrogates() {
    let mut session = LspSession::new();
    let uri = "file:///refs_test.ae";
    session.did_open(uri, 1, sample_crlf_source());
    let cancel = CancelToken::new();

    // `Point` on line 17: "/* 🚀 Point */ pub fn helper(p: Point) -> i64 {\r\n"
    // UTF-16 columns: "/* " (3) + "🚀" (2) + " Point */ pub fn helper(p: " (27) = 32..37
    let pos_point_param = Position::new(17, 33);

    let with_decl = session
        .references_json(uri, pos_point_param, true, &cancel)
        .expect("references with declaration succeeds");
    let locs = with_decl.as_array().expect("references array");
    // Occurrences in code (comments ignored):
    // line 1: `pub struct Point {` -> col 11..16
    // line 12: `impl Drawable for Point {` -> col 18..23
    // line 17: `/* 🚀 Point */ pub fn helper(p: Point) -> i64 {` -> col 32..37
    // line 23: `    let pt = Point { x: 1, y: 2 };` -> col 13..18
    assert_eq!(locs.len(), 4, "got: {with_decl}");
    let ranges: Vec<Range> = locs
        .iter()
        .map(|loc| {
            assert_eq!(loc.get("uri").and_then(JsonValue::as_str), Some(uri));
            Range::from_json(loc.get("range").expect("range")).expect("valid range")
        })
        .collect();
    assert_eq!(
        ranges,
        vec![
            Range::new(Position::new(1, 11), Position::new(1, 16)),
            Range::new(Position::new(12, 18), Position::new(12, 23)),
            Range::new(Position::new(17, 32), Position::new(17, 37)),
            Range::new(Position::new(23, 13), Position::new(23, 18)),
        ]
    );

    let without_decl = session
        .references_json(uri, pos_point_param, false, &cancel)
        .expect("references without declaration succeeds");
    let locs_no_decl = without_decl.as_array().expect("references array");
    assert_eq!(locs_no_decl.len(), 3, "got: {without_decl}");
    let ranges_no_decl: Vec<Range> = locs_no_decl
        .iter()
        .map(|loc| Range::from_json(loc.get("range").expect("range")).expect("valid range"))
        .collect();
    assert_eq!(
        ranges_no_decl,
        vec![
            Range::new(Position::new(12, 18), Position::new(12, 23)),
            Range::new(Position::new(17, 32), Position::new(17, 37)),
            Range::new(Position::new(23, 13), Position::new(23, 18)),
        ]
    );
}

#[test]
fn references_unknown_identifier_and_whitespace_return_empty() {
    let mut session = LspSession::new();
    let uri = "file:///refs_unknown.ae";
    session.did_open(uri, 1, sample_crlf_source());
    let cancel = CancelToken::new();

    // `unknown_ident` on line 24: `    let u = unknown_ident;` (col 12)
    let unknown = session
        .references_json(uri, Position::new(24, 14), true, &cancel)
        .expect("unknown identifier returns empty array");
    assert_eq!(unknown, JsonValue::Array(Vec::new()));

    // Whitespace on line 24 col 0
    let ws = session
        .references_json(uri, Position::new(24, 0), true, &cancel)
        .expect("whitespace returns empty array");
    assert_eq!(ws, JsonValue::Array(Vec::new()));
}

#[test]
fn completion_prefix_filtering_empty_prefix_and_deterministic_order() {
    let mut session = LspSession::new();
    let uri = "file:///complete_test.ae";
    session.did_open(uri, 1, sample_crlf_source());
    let cancel = CancelToken::new();

    // Empty prefix at start of line 24 (`    let u = ...`, col 4 right after spaces)
    let empty_prefix = session
        .completion_json(uri, Position::new(24, 4), &cancel)
        .expect("completion with empty prefix succeeds");
    let items = empty_prefix.as_array().expect("completion array");
    let labels: Vec<&str> = items
        .iter()
        .map(|item| {
            assert!(item.get("kind").and_then(JsonValue::as_u64).is_some());
            assert!(item.get("detail").and_then(JsonValue::as_str).is_some());
            item.get("label").and_then(JsonValue::as_str).expect("label")
        })
        .collect();

    // Verify deterministic lexicographical order and deduplication (e.g. `draw` appears once)
    let mut sorted = labels.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(labels, sorted, "labels must be sorted and deduplicated");

    // Verify document symbols across all kinds are present
    for expected_sym in [
        "Point", "x", "y", "Color", "Red", "Rgb", "Drawable", "draw", "helper",
    ] {
        assert!(
            labels.contains(&expected_sym),
            "missing symbol {expected_sym} in {labels:?}"
        );
    }

    // Verify all AE keywords are present
    for expected_kw in [
        "fn", "let", "mut", "struct", "enum", "trait", "impl", "if", "else", "while", "for",
        "match", "return", "pub", "use", "true", "false",
    ] {
        assert!(
            labels.contains(&expected_kw),
            "missing keyword {expected_kw} in {labels:?}"
        );
    }

    // Prefix filtering: cursor at end of `helper` on line 25 (`    return helper(pt);`, col 17)
    let hel_prefix = session
        .completion_json(uri, Position::new(25, 17), &cancel)
        .expect("completion with `helper` prefix succeeds");
    let hel_labels: Vec<&str> = hel_prefix
        .as_array()
        .expect("array")
        .iter()
        .filter_map(|item| item.get("label").and_then(JsonValue::as_str))
        .collect();
    assert_eq!(hel_labels, vec!["helper"]);

    // Prefix filtering matching both keyword (`struct` / `fn`) or symbol: `f` -> `false`, `fn`, `for`
    let f_src = "fn alpha() -> i64 { return 1; }\r\nlet v = f";
    let f_uri = "file:///complete_f.ae";
    session.did_open(f_uri, 1, f_src);
    let f_items = session
        .completion_json(f_uri, Position::new(1, 9), &cancel)
        .expect("completion with `f` prefix succeeds");
    let f_labels: Vec<&str> = f_items
        .as_array()
        .expect("array")
        .iter()
        .filter_map(|item| item.get("label").and_then(JsonValue::as_str))
        .collect();
    assert_eq!(f_labels, vec!["false", "fn", "for"]);
}

#[test]
fn json_rpc_router_dispatches_references_and_completion() {
    let mut session = LspSession::new();
    let uri = "file:///rpc_refs_complete.ae";
    session.did_open(uri, 1, sample_crlf_source());
    let cancel = CancelToken::new();

    // textDocument/references with default includeDeclaration (omitted context)
    let refs_req = JsonValue::parse(
        r#"{"jsonrpc":"2.0","id":10,"method":"textDocument/references","params":{"textDocument":{"uri":"file:///rpc_refs_complete.ae"},"position":{"line":25,"character":12}}}"#,
    )
    .expect("valid json");
    let refs_resp = session.handle_request(&refs_req, &cancel);
    assert_eq!(refs_resp.get("id").and_then(JsonValue::as_u64), Some(10));
    let refs_arr = refs_resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("result array");
    // `helper` appears at line 17 decl and line 25 call (comment on line 0 ignored)
    assert_eq!(refs_arr.len(), 2, "got: {refs_resp}");

    // textDocument/references with context.includeDeclaration = false
    let refs_no_decl_req = JsonValue::parse(
        r#"{"jsonrpc":"2.0","id":11,"method":"textDocument/references","params":{"textDocument":{"uri":"file:///rpc_refs_complete.ae"},"position":{"line":25,"character":12},"context":{"includeDeclaration":false}}}"#,
    )
    .expect("valid json");
    let refs_no_decl_resp = session.handle_request(&refs_no_decl_req, &cancel);
    let refs_no_decl_arr = refs_no_decl_resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("result array");
    assert_eq!(refs_no_decl_arr.len(), 1, "got: {refs_no_decl_resp}");

    // textDocument/completion via router
    let comp_req = JsonValue::parse(
        r#"{"jsonrpc":"2.0","id":12,"method":"textDocument/completion","params":{"textDocument":{"uri":"file:///rpc_refs_complete.ae"},"position":{"line":25,"character":17}}}"#,
    )
    .expect("valid json");
    let comp_resp = session.handle_request(&comp_req, &cancel);
    assert_eq!(comp_resp.get("id").and_then(JsonValue::as_u64), Some(12));
    let comp_arr = comp_resp
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("completion result array");
    assert_eq!(comp_arr.len(), 1);
    assert_eq!(
        comp_arr[0].get("label").and_then(JsonValue::as_str),
        Some("helper")
    );
}
