use std::collections::BTreeMap;

use ae_lsp::{
    CancelToken, JsonErrorKind, JsonValue, LineIndex, LspSession, LspSymbolKind, Position, Range,
    SessionError, TextDocumentContentChangeEvent,
};
use ae_query::{QueryKey, QueryKind};

#[test]
fn json_surrogate_pair_decoding_and_roundtrip() {
    let parsed = JsonValue::parse(r#"{"emoji":"\uD83D\uDE00","text":"a\n\t\"b"}"#)
        .expect("surrogate pair should parse");
    assert_eq!(parsed.get("emoji").and_then(JsonValue::as_str), Some("😀"));
    assert_eq!(
        parsed.get("text").and_then(JsonValue::as_str),
        Some("a\n\t\"b")
    );

    // Supplementary CJK character U+20000 -> \uD840\uDC00
    let cjk = JsonValue::parse(r#""\uD840\uDC00""#).expect("supplementary CJK surrogate pair");
    assert_eq!(cjk.as_str(), Some("\u{20000}"));

    // Round-trip serialization and re-parse.
    let serialized = parsed.serialize();
    let reparsed = JsonValue::parse(&serialized).expect("re-parse serialized JSON");
    assert_eq!(parsed, reparsed);
}

#[test]
fn json_rejects_lone_surrogates_and_malformed_escapes() {
    // Lone high surrogate at end of string
    let err = JsonValue::parse(r#""\uD83D""#).expect_err("lone high surrogate must fail");
    assert_eq!(err.kind, JsonErrorKind::LoneSurrogate);

    // High surrogate followed by non-surrogate \u0041
    let err = JsonValue::parse(r#""\uD83D\u0041""#).expect_err("high + BMP must fail");
    assert_eq!(err.kind, JsonErrorKind::LoneSurrogate);

    // High surrogate followed by another high surrogate
    let err = JsonValue::parse(r#""\uD83D\uD83D""#).expect_err("high + high must fail");
    assert_eq!(err.kind, JsonErrorKind::LoneSurrogate);

    // Lone low surrogate
    let err = JsonValue::parse(r#""\uDE00""#).expect_err("lone low surrogate must fail");
    assert_eq!(err.kind, JsonErrorKind::LoneSurrogate);

    // Truncated \u escape
    let err = JsonValue::parse(r#""\u12""#).expect_err("short unicode escape must fail");
    assert_eq!(err.kind, JsonErrorKind::InvalidEscape);

    // Non-hex \u escape
    let err = JsonValue::parse(r#""\u12GZ""#).expect_err("non-hex unicode escape must fail");
    assert_eq!(err.kind, JsonErrorKind::InvalidEscape);

    // Unknown escape
    let err = JsonValue::parse(r#""\q""#).expect_err("unknown escape must fail");
    assert_eq!(err.kind, JsonErrorKind::InvalidEscape);

    // Unescaped control char
    let err = JsonValue::parse("\"a\nb\"").expect_err("unescaped newline must fail");
    assert_eq!(err.kind, JsonErrorKind::UnescapedControlChar);

    // Trailing characters
    let err = JsonValue::parse("123 456").expect_err("trailing token must fail");
    assert_eq!(err.kind, JsonErrorKind::TrailingCharacters);

    // Leading zero number
    let err = JsonValue::parse("01").expect_err("leading zero must fail");
    assert_eq!(err.kind, JsonErrorKind::InvalidNumber);
}

#[test]
fn json_object_and_array_serialization_roundtrip() {
    let mut obj = BTreeMap::new();
    obj.insert("null".to_owned(), JsonValue::Null);
    obj.insert("bool".to_owned(), JsonValue::Bool(true));
    obj.insert("int".to_owned(), JsonValue::Number(42.0));
    obj.insert(
        "arr".to_owned(),
        JsonValue::Array(vec![
            JsonValue::String("中文😀".to_owned()),
            JsonValue::Bool(false),
        ]),
    );
    let value = JsonValue::Object(obj);
    let json = value.serialize();
    let reparsed = JsonValue::parse(&json).expect("round-trip object");
    assert_eq!(value, reparsed);
}

#[test]
fn position_utf16_utf8_conversions_across_emoji_tabs_cjk_and_crlf() {
    // Line 0: "\t中😀a\r\n"
    //   '\t'  -> byte 0..1  (UTF-16 col 0..1)
    //   '中'  -> byte 1..4  (UTF-16 col 1..2)
    //   '😀'  -> byte 4..8  (UTF-16 col 2..4, 2 UTF-16 units)
    //   'a'   -> byte 8..9  (UTF-16 col 4..5)
    //   "\r\n"-> byte 9..11
    // Line 1: "\u{20000}b\n"
    //   '\u{20000}' -> byte 11..15 (UTF-16 col 0..2, 2 UTF-16 units)
    //   'b'         -> byte 15..16 (UTF-16 col 2..3)
    //   '\n'        -> byte 16..17
    // Line 2: "end" (byte 17..20)
    let text = "\t中😀a\r\n\u{20000}b\nend";
    let index = LineIndex::new(text);

    assert_eq!(index.line_count(), 3);

    // Line 0 exact boundaries
    assert_eq!(index.offset_to_position(text, 0), Position::new(0, 0));
    assert_eq!(index.offset_to_position(text, 1), Position::new(0, 1));
    assert_eq!(index.offset_to_position(text, 4), Position::new(0, 2));
    assert_eq!(index.offset_to_position(text, 8), Position::new(0, 4));
    assert_eq!(index.offset_to_position(text, 9), Position::new(0, 5));
    // Offset on '\n' in "\r\n" clamps to line end before "\r\n"
    assert_eq!(index.offset_to_position(text, 10), Position::new(0, 5));

    // Mid-UTF-8 byte inside '😀' (byte 6) floors to start of '😀' (col 2)
    assert_eq!(index.offset_to_position(text, 6), Position::new(0, 2));

    // Position -> offset
    assert_eq!(index.position_to_offset(text, Position::new(0, 0)), 0);
    assert_eq!(index.position_to_offset(text, Position::new(0, 1)), 1);
    assert_eq!(index.position_to_offset(text, Position::new(0, 2)), 4);
    // Mid-surrogate-pair UTF-16 column (col 3) floors to start of '😀' (byte 4)
    assert_eq!(index.position_to_offset(text, Position::new(0, 3)), 4);
    assert_eq!(index.position_to_offset(text, Position::new(0, 4)), 8);
    assert_eq!(index.position_to_offset(text, Position::new(0, 5)), 9);
    // Out-of-bounds character on line 0 clamps to line_end (9, before \r\n)
    assert_eq!(index.position_to_offset(text, Position::new(0, 99)), 9);

    // Line 1 supplementary CJK
    assert_eq!(index.offset_to_position(text, 11), Position::new(1, 0));
    assert_eq!(index.offset_to_position(text, 15), Position::new(1, 2));
    assert_eq!(index.offset_to_position(text, 16), Position::new(1, 3));
    assert_eq!(index.position_to_offset(text, Position::new(1, 0)), 11);
    assert_eq!(index.position_to_offset(text, Position::new(1, 1)), 11);
    assert_eq!(index.position_to_offset(text, Position::new(1, 2)), 15);
    assert_eq!(index.position_to_offset(text, Position::new(1, 3)), 16);

    // Out-of-bounds line and offset clamping
    assert_eq!(index.position_to_offset(text, Position::new(99, 0)), text.len());
    assert_eq!(index.offset_to_position(text, 9999), Position::new(2, 3));
}

#[test]
fn incremental_did_change_matches_fresh_did_open_buffer_and_diagnostics() {
    let initial = "fn main() {\n    // 😀\n    let x = 1;\n}\nfn broken(\n";
    let expected_final = "fn main() {\n    // 😀中文\n    let x = 42;\n}\nfn broken(\n";

    let mut incremental_session = LspSession::new();
    incremental_session.did_open("file:///test.ae", 1, initial);

    // Apply two sequential incremental edits in one did_change batch:
    // 1. Append "中文" after "😀" on line 1 (UTF-16 col 9: "    // " is 7 + "😀" is 2 = 9).
    // 2. Replace "1" on line 2 with "42".
    let changes = vec![
        TextDocumentContentChangeEvent::incremental(
            Range::new(Position::new(1, 9), Position::new(1, 9)),
            "中文",
        ),
        TextDocumentContentChangeEvent::incremental(
            Range::new(Position::new(2, 12), Position::new(2, 13)),
            "42",
        ),
    ];
    incremental_session
        .did_change("file:///test.ae", 2, &changes)
        .expect("incremental did_change succeeds");

    assert_eq!(
        incremental_session.document_text("file:///test.ae"),
        Some(expected_final)
    );
    assert_eq!(incremental_session.document_version("file:///test.ae"), Some(2));

    let mut fresh_session = LspSession::new();
    fresh_session.did_open("file:///test.ae", 2, expected_final);

    let cancel = CancelToken::new();
    let inc_diags = incremental_session
        .diagnostics("file:///test.ae", &cancel)
        .expect("incremental diagnostics");
    let fresh_diags = fresh_session
        .diagnostics("file:///test.ae", &cancel)
        .expect("fresh diagnostics");
    assert_eq!(inc_diags, fresh_diags);
    assert!(!inc_diags.is_empty(), "invalid syntax should produce diagnostics");

    // Full-document sync via did_change
    incremental_session
        .did_change(
            "file:///test.ae",
            3,
            &[TextDocumentContentChangeEvent::full("fn main() {}\n")],
        )
        .expect("full did_change succeeds");
    let clean_diags = incremental_session
        .diagnostics("file:///test.ae", &cancel)
        .expect("clean diagnostics");
    assert!(clean_diags.is_empty());
}

#[test]
fn early_cutoff_across_private_body_edits_via_query_db() {
    let mut session = LspSession::new();
    let lib_uri = "file:///lib.ae";
    let app_uri = "file:///app.ae";

    let lib_v1 = "pub fn helper() -> i64 {\n    return 1;\n}\n";
    let app_src = "use lib;\npub fn main() -> i64 {\n    return 0;\n}\n";

    let _lib_id = session.did_open(lib_uri, 1, lib_v1);
    let app_id = session.did_open(app_uri, 1, app_src);
    session
        .register_import(app_uri, lib_uri)
        .expect("register import edge");

    let cancel = CancelToken::new();
    let check_1 = session
        .check_with_cancel(app_uri, &cancel)
        .expect("initial check succeeds");
    let app_check_key = QueryKey {
        kind: QueryKind::CheckFile,
        file: app_id,
    };
    assert_eq!(session.db().recompute_count(app_check_key), 1);

    // Edit only the private body of helper() in lib.ae (1 -> 999).
    session
        .did_change(
            lib_uri,
            2,
            &[TextDocumentContentChangeEvent::incremental(
                Range::new(Position::new(1, 11), Position::new(1, 12)),
                "999",
            )],
        )
        .expect("edit private body");

    let check_2 = session
        .check_with_cancel(app_uri, &cancel)
        .expect("post-edit check succeeds");
    assert_eq!(check_1.fingerprint, check_2.fingerprint);
    // Early cutoff: app.ae's CheckFile query must NOT recompute!
    assert_eq!(session.db().recompute_count(app_check_key), 1);
}

#[test]
fn cancel_token_aborts_stale_queries_and_close_removes_document() {
    let mut session = LspSession::new();
    let uri = "file:///cancel.ae";
    session.did_open(uri, 1, "fn main() {}\n");

    let cancel = CancelToken::new();
    cancel.cancel();

    assert_eq!(
        session.diagnostics(uri, &cancel),
        Err(SessionError::Cancelled)
    );
    assert_eq!(
        session.check_with_cancel(uri, &cancel),
        Err(SessionError::Cancelled)
    );

    assert!(session.did_close(uri));
    assert!(!session.is_open(uri));
    assert!(!session.did_close(uri));

    let active = CancelToken::new();
    assert_eq!(
        session.diagnostics(uri, &active),
        Err(SessionError::UnknownDocument(uri.to_owned()))
    );
}

#[test]
fn position_empty_text_and_range_clamping_roundtrips() {
    let empty = "";
    let empty_idx = LineIndex::new(empty);
    assert_eq!(empty_idx.line_count(), 1);
    assert_eq!(empty_idx.offset_to_position(empty, 0), Position::new(0, 0));
    assert_eq!(empty_idx.offset_to_position(empty, 42), Position::new(0, 0));
    assert_eq!(empty_idx.position_to_offset(empty, Position::new(0, 0)), 0);
    assert_eq!(empty_idx.position_to_offset(empty, Position::new(5, 9)), 0);
    assert_eq!(
        empty_idx.range_to_offsets(empty, Range::new(Position::new(2, 3), Position::new(0, 1))),
        0..0
    );

    // Inverted ranges clamp without panicking and remain non-inverted.
    let text = "a😀b\nc";
    let idx = LineIndex::new(text);
    let inverted = Range::new(Position::new(1, 1), Position::new(0, 1));
    assert_eq!(idx.range_to_offsets(text, inverted), 8..8);
    // Intentional inverted range to verify offsets_to_range clamps without panicking.
    #[allow(clippy::reversed_empty_ranges)]
    let inverted_offsets = 6..1;
    assert_eq!(
        idx.offsets_to_range(text, inverted_offsets),
        Range::new(Position::new(0, 4), Position::new(0, 4))
    );
    // Round-trip every valid char boundary in text.
    for (byte_idx, _) in text.char_indices() {
        let pos = idx.offset_to_position(text, byte_idx);
        assert_eq!(idx.position_to_offset(text, pos), byte_idx);
    }
}

#[test]
fn json_lowercase_surrogates_truncated_pair_and_integer_bounds() {
    let lower = JsonValue::parse(r#""\ud83d\ude80""#).expect("lowercase surrogate pair");
    assert_eq!(lower.as_str(), Some("🚀"));

    let truncated = JsonValue::parse(r#""\uD83D\u12""#).expect_err("truncated low surrogate");
    assert_eq!(truncated.kind, JsonErrorKind::InvalidEscape);

    // 2^63 cannot be represented as i64; as_i64 must reject it instead of saturating.
    let two_pow_63 = JsonValue::Number(9_223_372_036_854_775_808.0);
    assert_eq!(two_pow_63.as_i64(), None);

    // 2^64 cannot be represented as u64; as_u64 must reject it instead of saturating.
    let two_pow_64 = JsonValue::Number(18_446_744_073_709_551_616.0);
    assert_eq!(two_pow_64.as_u64(), None);
}

#[test]
fn public_signature_edit_invalidates_dependents_and_updates_interface_hash() {
    let mut session = LspSession::new();
    let lib_uri = "file:///lib.ae";
    let app_uri = "file:///app.ae";

    let lib_v1 = "pub fn helper() -> i64 {\n    return 1;\n}\n";
    let app_src = "use lib;\npub fn main() -> i64 {\n    return 0;\n}\n";

    session.did_open(lib_uri, 1, lib_v1);
    session.did_open(app_uri, 1, app_src);
    session
        .register_import(app_uri, lib_uri)
        .expect("register import edge");

    let cancel = CancelToken::new();
    let fp_v1 = session
        .interface_fingerprint(lib_uri, &cancel)
        .expect("initial lib interface fp");
    assert_eq!(session.last_interface_fingerprint(lib_uri), Some(fp_v1));

    let check_v1 = session
        .check_with_cancel(app_uri, &cancel)
        .expect("initial app check");
    assert_eq!(session.recompute_count(app_uri, QueryKind::CheckFile), Some(1));

    // Private body edit preserves interface fingerprint and does not recompute app.
    session
        .did_change(
            lib_uri,
            2,
            &[TextDocumentContentChangeEvent::incremental(
                Range::new(Position::new(1, 11), Position::new(1, 12)),
                "42",
            )],
        )
        .expect("private body edit");
    let fp_v2 = session
        .interface_fingerprint(lib_uri, &cancel)
        .expect("post-body-edit interface fp");
    assert_eq!(fp_v1, fp_v2);
    let _ = session
        .check_with_cancel(app_uri, &cancel)
        .expect("app check after private body edit");
    assert_eq!(session.recompute_count(app_uri, QueryKind::CheckFile), Some(1));

    // Public signature edit (helper -> helper_v2) changes interface fingerprint & invalidates app.
    session
        .did_change(
            lib_uri,
            3,
            &[TextDocumentContentChangeEvent::incremental(
                Range::new(Position::new(0, 7), Position::new(0, 13)),
                "helper_v2",
            )],
        )
        .expect("public signature edit");
    assert_eq!(session.last_interface_fingerprint(lib_uri), None);
    let fp_v3 = session
        .interface_fingerprint(lib_uri, &cancel)
        .expect("post-sig-edit interface fp");
    assert_ne!(fp_v2, fp_v3);
    let check_v3 = session
        .check_with_cancel(app_uri, &cancel)
        .expect("app check after public signature edit");
    assert_ne!(check_v1.fingerprint, check_v3.fingerprint);
    assert_eq!(session.recompute_count(app_uri, QueryKind::CheckFile), Some(2));
}

#[test]
fn malformed_buffer_symbols_and_close_reopen_invalidation() {
    let mut session = LspSession::new();
    let uri = "file:///malformed.ae";
    let cancel = CancelToken::new();

    // Malformed buffer with surrogate-pair emoji comment and broken declaration.
    session.did_open(
        uri,
        1,
        "// 😀\npub fn ok() -> i64 {\n    return 1;\n}\nfn broken(\n",
    );

    let diags = session
        .diagnostics(uri, &cancel)
        .expect("malformed buffer yields diagnostics without panicking");
    assert!(!diags.is_empty());
    assert!(session.last_interface_fingerprint(uri).is_some());

    let symbols = session
        .document_symbols(uri, &cancel)
        .expect("document_symbols succeeds on partial/malformed buffer");
    assert!(
        symbols
            .iter()
            .any(|s| s.name == "ok" && s.kind == LspSymbolKind::Function && s.public)
    );

    // Out-of-range incremental edit clamps cleanly without panicking.
    session
        .did_change(
            uri,
            2,
            &[TextDocumentContentChangeEvent::incremental(
                Range::new(Position::new(99, 99), Position::new(99, 99)),
                "}\n",
            )],
        )
        .expect("out-of-bounds edit clamps cleanly");

    // Closing clears open-document state and tracked interface hash.
    assert!(session.did_close(uri));
    assert_eq!(session.last_interface_fingerprint(uri), None);
    assert_eq!(
        session.document_symbols(uri, &cancel),
        Err(SessionError::UnknownDocument(uri.to_owned()))
    );
    assert_eq!(
        session.interface_fingerprint(uri, &cancel),
        Err(SessionError::UnknownDocument(uri.to_owned()))
    );

    // Reopening with clean content invalidates previous malformed diagnostics.
    session.did_open(uri, 1, "pub fn clean() {}\n");
    let clean_diags = session
        .diagnostics(uri, &cancel)
        .expect("reopened clean buffer diagnostics");
    assert!(clean_diags.is_empty());
    let clean_symbols = session
        .document_symbols(uri, &cancel)
        .expect("reopened clean buffer symbols");
    assert_eq!(clean_symbols.len(), 1);
    assert_eq!(clean_symbols[0].name, "clean");
}

#[test]
fn relative_imports_follow_open_change_close_and_reopen() {
    let mut session = LspSession::new();
    let cancel = CancelToken::new();
    let app = "file:///C:/workspace/apps/main.ae";
    let lib = "file:///C:/workspace/model/types.ae";
    let source = r#"use "../model/./types.ae"; fn read(x: Data) -> i64 { return x.key; }"#;
    session.did_open(app, 1, source);
    let check = |s: &mut LspSession| s.check_with_cancel(app, &cancel).unwrap().imported_interfaces;
    assert!(check(&mut session).is_empty());
    let id = session.did_open(lib, 1, "pub struct Data { key: i64 }");
    let first = check(&mut session);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].0, id);
    session.did_change(lib, 2, &[TextDocumentContentChangeEvent::full("pub struct Data { key: bool }")]).unwrap();
    assert_ne!(check(&mut session), first);
    assert!(session.did_close(lib));
    assert!(check(&mut session).is_empty());
    assert_eq!(session.did_open(lib, 3, "pub struct Data { key: i64 }"), id);
    assert_eq!(check(&mut session), first);
    session.did_change(app, 2, &[TextDocumentContentChangeEvent::full("fn main() {}")]).unwrap();
    assert!(check(&mut session).is_empty());
}
