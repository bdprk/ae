use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::process::{Command, Stdio};

use ae_lsp::{JsonValue, read_lsp_message, write_lsp_message};

/// The ae-lsp binary under test. `CARGO_BIN_EXE_ae-lsp` is not exported by
/// every Cargo version for a hyphenated binary target, so fall back to the
/// sibling of the integration-test executable's `deps` directory.
fn ae_lsp_binary() -> std::path::PathBuf {
    if let Some(path) = option_env!("CARGO_BIN_EXE_ae-lsp") {
        return std::path::PathBuf::from(path);
    }
    let exe = std::env::current_exe().expect("test binary path");
    let dir = exe
        .parent()
        .and_then(|deps| deps.parent())
        .expect("target profile directory");
    dir.join(if cfg!(windows) { "ae-lsp.exe" } else { "ae-lsp" })
}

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

fn text_doc_only_params(uri: &str) -> JsonValue {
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
fn ae_lsp_binary_handles_stdio_session_and_exits_zero() {
    let uri = "file:///bin_session.ae";
    let src = concat!(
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

    let mut input = Vec::new();
    push_frame(&mut input, &rpc_request(1, "initialize", empty_obj()));
    push_frame(&mut input, &rpc_notification("initialized", Some(empty_obj())));
    push_frame(
        &mut input,
        &rpc_notification("textDocument/didOpen", Some(did_open_params(uri, 1, src))),
    );
    push_frame(
        &mut input,
        &rpc_request(2, "textDocument/documentSymbol", text_doc_only_params(uri)),
    );
    push_frame(
        &mut input,
        &rpc_request(3, "textDocument/hover", text_doc_pos_params(uri, 11, 12)),
    );
    push_frame(&mut input, &rpc_request(4, "shutdown", JsonValue::Null));
    push_frame(&mut input, &rpc_notification("exit", None));

    let mut child = Command::new(ae_lsp_binary())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ae-lsp binary");

    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(&input)
        .expect("write framed requests");

    let output = child.wait_with_output().expect("wait for ae-lsp");
    assert_eq!(
        output.status.code(),
        Some(0),
        "expected exit code 0, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty(), "expected empty stderr");

    let frames = read_all_frames(&output.stdout);
    assert_eq!(frames.len(), 5, "expected 5 framed messages, got {frames:?}");

    // 1. initialize response
    assert_eq!(frames[0].get("id").and_then(JsonValue::as_f64), Some(1.0));
    assert_eq!(
        frames[0]
            .get("result")
            .and_then(|r| r.get("serverInfo"))
            .and_then(|s| s.get("name"))
            .and_then(JsonValue::as_str),
        Some("ae-lsp")
    );

    // 2. publishDiagnostics notification from didOpen
    assert_eq!(
        frames[1].get("method").and_then(JsonValue::as_str),
        Some("textDocument/publishDiagnostics")
    );
    assert_eq!(
        frames[1]
            .get("params")
            .and_then(|p| p.get("uri"))
            .and_then(JsonValue::as_str),
        Some(uri)
    );
    assert_eq!(
        frames[1]
            .get("params")
            .and_then(|p| p.get("diagnostics"))
            .and_then(JsonValue::as_array)
            .map(<[JsonValue]>::len),
        Some(0)
    );

    // 3. documentSymbol response
    assert_eq!(frames[2].get("id").and_then(JsonValue::as_f64), Some(2.0));
    let symbols = frames[2]
        .get("result")
        .and_then(JsonValue::as_array)
        .expect("documentSymbol result array");
    let symbol_names: Vec<&str> = symbols
        .iter()
        .filter_map(|s| s.get("name").and_then(JsonValue::as_str))
        .collect();
    assert_eq!(symbol_names, vec!["Point", "helper", "entry"]);

    // 4. hover response on `helper`
    assert_eq!(frames[3].get("id").and_then(JsonValue::as_f64), Some(3.0));
    let hover_contents = frames[3]
        .get("result")
        .and_then(|r| r.get("contents"))
        .expect("hover contents");
    assert!(hover_contents != &JsonValue::Null);

    // 5. shutdown response
    assert_eq!(frames[4].get("id").and_then(JsonValue::as_f64), Some(4.0));
    assert_eq!(frames[4].get("result"), Some(&JsonValue::Null));
}

#[test]
fn ae_lsp_binary_exits_one_on_transport_error() {
    let mut child = Command::new(ae_lsp_binary())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ae-lsp binary");

    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(b"Content-Length: not-a-number\r\n\r\n")
        .expect("write malformed frame");

    let output = child.wait_with_output().expect("wait for ae-lsp");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("ae-lsp:"),
        "expected error message on stderr, got: {stderr:?}"
    );
}
