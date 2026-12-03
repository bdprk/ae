use ae_lsp::{CancelToken, JsonValue, LspSession, Position, Range, extract_identifier_at};
use ae_lsp::LineIndex;

fn sample_crlf_source() -> &'static str {
    concat!(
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
        "    let c = Color::Rgb(1, 2, 3);\r\n",
        "    let d = p.draw();\r\n",
        "    return p.x + d;\r\n",
        "}\r\n",
        "fn main() -> i64 {\r\n",
        "    let pt = Point { x: 1, y: 2 };\r\n",
        "    return helper(pt);\r\n",
        "}\r\n",
    )
}

#[test]
fn hover_covers_functions_structs_enums_traits_fields_variants_and_methods() {
    let mut session = LspSession::new();
    let uri = "file:///nav_hover.ae";
    session.did_open(uri, 1, sample_crlf_source());
    let cancel = CancelToken::new();

    // Hover on `Point` in `pub fn helper(p: Point) -> i64` (line 17: "/* 🚀 */ pub fn helper(p: Point)" -> `Point` starts at UTF-16 col 26)
    let hover_struct = session
        .hover_json(uri, Position::new(17, 27), &cancel)
        .expect("hover on struct succeeds");
    let struct_md = hover_struct
        .get("contents")
        .and_then(|c| c.get("value"))
        .and_then(JsonValue::as_str)
        .expect("markdown value");
    assert_eq!(
        hover_struct
            .get("contents")
            .and_then(|c| c.get("kind"))
            .and_then(JsonValue::as_str),
        Some("markdown")
    );
    assert!(struct_md.contains("pub struct Point"), "got: {struct_md}");
    assert_eq!(
        Range::from_json(hover_struct.get("range").expect("hover range")),
        Some(Range::new(Position::new(17, 26), Position::new(17, 31)))
    );

    // Hover on `helper` call site in `return helper(pt);` (line 24, col 11..17)
    let hover_fn = session
        .hover_json(uri, Position::new(24, 13), &cancel)
        .expect("hover on fn succeeds");
    let fn_md = hover_fn
        .get("contents")
        .and_then(|c| c.get("value"))
        .and_then(JsonValue::as_str)
        .expect("fn markdown");
    assert!(
        fn_md.contains("pub fn helper(p: Point) -> i64"),
        "got: {fn_md}"
    );

    // Hover on `Color` in `Color::Rgb` (line 18, col 12..17)
    let hover_enum = session
        .hover_json(uri, Position::new(18, 12), &cancel)
        .expect("hover on enum succeeds");
    let enum_md = hover_enum
        .get("contents")
        .and_then(|c| c.get("value"))
        .and_then(JsonValue::as_str)
        .expect("enum markdown");
    assert!(enum_md.contains("enum Color"), "got: {enum_md}");

    // Hover on `Rgb` in `Color::Rgb` (line 18, col 19..22)
    let hover_variant = session
        .hover_json(uri, Position::new(18, 20), &cancel)
        .expect("hover on variant succeeds");
    let variant_md = hover_variant
        .get("contents")
        .and_then(|c| c.get("value"))
        .and_then(JsonValue::as_str)
        .expect("variant markdown");
    assert!(
        variant_md.contains("Color::Rgb(i64, i64, i64)"),
        "got: {variant_md}"
    );

    // Hover on `Drawable` in `trait Drawable` (line 9, col 6..14)
    let hover_trait = session
        .hover_json(uri, Position::new(9, 8), &cancel)
        .expect("hover on trait succeeds");
    let trait_md = hover_trait
        .get("contents")
        .and_then(|c| c.get("value"))
        .and_then(JsonValue::as_str)
        .expect("trait markdown");
    assert!(trait_md.contains("trait Drawable"), "got: {trait_md}");

    // Hover on `draw` in `let d = p.draw();` (line 19, col 14..18)
    let hover_method = session
        .hover_json(uri, Position::new(19, 15), &cancel)
        .expect("hover on method succeeds");
    let method_md = hover_method
        .get("contents")
        .and_then(|c| c.get("value"))
        .and_then(JsonValue::as_str)
        .expect("method markdown");
    assert!(method_md.contains("fn draw(self) -> i64"), "got: {method_md}");

    // Hover on `x` in `return p.x + d;` (line 20, col 13)
    let hover_field = session
        .hover_json(uri, Position::new(20, 13), &cancel)
        .expect("hover on field succeeds");
    let field_md = hover_field
        .get("contents")
        .and_then(|c| c.get("value"))
        .and_then(JsonValue::as_str)
        .expect("field markdown");
    assert!(field_md.contains("Point.x: i64"), "got: {field_md}");
}

#[test]
fn definition_resolves_call_sites_and_type_references_with_crlf_and_surrogates() {
    let mut session = LspSession::new();
    let uri = "file:///nav_def.ae";
    session.did_open(uri, 1, sample_crlf_source());
    let cancel = CancelToken::new();

    // Goto-definition from `helper` call site on line 24 -> line 17 col 16..22 (after `/* 🚀 */ pub fn `)
    let def_fn = session
        .definition_json(uri, Position::new(24, 14), &cancel)
        .expect("def on fn call");
    assert_eq!(def_fn.get("uri").and_then(JsonValue::as_str), Some(uri));
    assert_eq!(
        Range::from_json(def_fn.get("range").expect("def range")),
        Some(Range::new(Position::new(17, 16), Position::new(17, 22)))
    );

    // Goto-definition from `Point` type reference on line 17 -> line 1 col 11..16
    let def_struct = session
        .definition_json(uri, Position::new(17, 28), &cancel)
        .expect("def on struct ref");
    assert_eq!(def_struct.get("uri").and_then(JsonValue::as_str), Some(uri));
    assert_eq!(
        Range::from_json(def_struct.get("range").expect("def range")),
        Some(Range::new(Position::new(1, 11), Position::new(1, 16)))
    );

    // Goto-definition from `Drawable` in `impl Drawable for Point` (line 12, col 5..13) -> line 9 col 6..14
    let def_trait = session
        .definition_json(uri, Position::new(12, 7), &cancel)
        .expect("def on trait ref");
    assert_eq!(
        Range::from_json(def_trait.get("range").expect("def range")),
        Some(Range::new(Position::new(9, 6), Position::new(9, 14)))
    );

    // Goto-definition from `p.draw()` (line 19, col 15) -> impl method `draw` on line 13 col 7..11
    let def_method = session
        .definition_json(uri, Position::new(19, 15), &cancel)
        .expect("def on method call");
    assert_eq!(
        Range::from_json(def_method.get("range").expect("def range")),
        Some(Range::new(Position::new(13, 7), Position::new(13, 11)))
    );
}

#[test]
fn missing_symbol_whitespace_numbers_and_surrogate_interior_return_null() {
    let mut session = LspSession::new();
    let uri = "file:///nulls.ae";
    let src = "/* 🚀 */ fn known() -> i64 {\r\n    let x = 42;\r\n    return unknown_sym;\r\n}\r\n";
    session.did_open(uri, 1, src);
    let cancel = CancelToken::new();

    // Unknown identifier
    assert_eq!(
        session.hover_json(uri, Position::new(2, 14), &cancel).unwrap(),
        JsonValue::Null
    );
    assert_eq!(
        session
            .definition_json(uri, Position::new(2, 14), &cancel)
            .unwrap(),
        JsonValue::Null
    );

    // Numeric literal `42`
    assert_eq!(
        session.hover_json(uri, Position::new(1, 12), &cancel).unwrap(),
        JsonValue::Null
    );

    // Inside emoji surrogate pair on line 0 (`/* 🚀 */`, 🚀 is at UTF-16 cols 3..5)
    assert_eq!(
        session.hover_json(uri, Position::new(0, 4), &cancel).unwrap(),
        JsonValue::Null
    );

    // Out of bounds line / column
    assert_eq!(
        session
            .definition_json(uri, Position::new(99, 10), &cancel)
            .unwrap(),
        JsonValue::Null
    );
    assert_eq!(
        session
            .hover_json(uri, Position::new(0, 200), &cancel)
            .unwrap(),
        JsonValue::Null
    );

    // Unicode identifier extraction check
    let uni = "fn αβγ() {}\r\n";
    let idx = LineIndex::new(uni);
    let (ident, _, range) =
        extract_identifier_at(uni, &idx, Position::new(0, 4)).expect("unicode ident");
    assert_eq!(ident, "αβγ");
    assert_eq!(range, Range::new(Position::new(0, 3), Position::new(0, 6)));
}

#[test]
fn unified_json_rpc_router_dispatches_all_methods_and_returns_method_not_found() {
    let mut session = LspSession::new();
    let uri = "file:///router.ae";
    session.did_open(uri, 1, "fn alpha() -> i64 {\r\n    return alpha();\r\n}\r\n");
    let cancel = CancelToken::new();

    // 1. textDocument/documentSymbol via handle_request
    let sym_req = JsonValue::parse(
        r#"{"jsonrpc":"2.0","id":1,"method":"textDocument/documentSymbol","params":{"textDocument":{"uri":"file:///router.ae"}}}"#,
    )
    .unwrap();
    let sym_resp = session.handle_request(&sym_req, &cancel);
    assert_eq!(sym_resp.get("id").and_then(JsonValue::as_i64), Some(1));
    assert_eq!(
        sym_resp
            .get("result")
            .and_then(JsonValue::as_array)
            .map(|a| a.len()),
        Some(1)
    );

    // 2. textDocument/hover via handle_request (and handle_hover_request)
    let hover_req = JsonValue::parse(
        r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///router.ae"},"position":{"line":1,"character":12}}}"#,
    )
    .unwrap();
    let hover_resp = session.handle_request(&hover_req, &cancel);
    assert_eq!(hover_resp.get("id").and_then(JsonValue::as_i64), Some(2));
    let hover_val = hover_resp
        .get("result")
        .and_then(|r| r.get("contents"))
        .and_then(|c| c.get("value"))
        .and_then(JsonValue::as_str)
        .expect("hover contents");
    assert!(hover_val.contains("fn alpha() -> i64"));
    assert_eq!(session.handle_hover_request(&hover_req, &cancel), hover_resp);

    // 3. textDocument/definition via handle_request (and handle_definition_request)
    let def_req = JsonValue::parse(
        r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/definition","params":{"textDocument":{"uri":"file:///router.ae"},"position":{"line":1,"character":12}}}"#,
    )
    .unwrap();
    let def_resp = session.handle_request(&def_req, &cancel);
    assert_eq!(def_resp.get("id").and_then(JsonValue::as_i64), Some(3));
    assert_eq!(
        def_resp
            .get("result")
            .and_then(|r| r.get("uri"))
            .and_then(JsonValue::as_str),
        Some(uri)
    );
    assert_eq!(
        Range::from_json(
            def_resp
                .get("result")
                .and_then(|r| r.get("range"))
                .expect("location range")
        ),
        Some(Range::new(Position::new(0, 3), Position::new(0, 8)))
    );
    assert_eq!(
        session.handle_definition_request(&def_req, &cancel),
        def_resp
    );

    // 4. Unknown method -> -32601 MethodNotFound
    let unknown_req =
        JsonValue::parse(r#"{"jsonrpc":"2.0","id":4,"method":"textDocument/unknownMethod"}"#)
            .unwrap();
    let unknown_resp = session.handle_request(&unknown_req, &cancel);
    assert_eq!(
        unknown_resp
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32601)
    );

    // 5. Missing position -> -32602 InvalidParams
    let bad_params_req = JsonValue::parse(
        r#"{"jsonrpc":"2.0","id":5,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///router.ae"}}}"#,
    )
    .unwrap();
    let bad_params_resp = session.handle_request(&bad_params_req, &cancel);
    assert_eq!(
        bad_params_resp
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32602)
    );

    // 6. Cancelled token -> -32800 RequestCancelled
    let cancelled = CancelToken::new();
    cancelled.cancel();
    let cancel_resp = session.handle_request(&def_req, &cancelled);
    assert_eq!(
        cancel_resp
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32800)
    );
}
