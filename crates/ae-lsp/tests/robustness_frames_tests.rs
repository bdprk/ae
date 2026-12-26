//! Robustness: malformed JSON-RPC frames must produce structured errors or
//! silence, never a panic. Mirrors the legacy in-crate server's robustness
//! contract (checklist §8 Hard Rule 3) for the `ae-lsp` replacement loop.

use std::io::Cursor;

use ae_lsp::serve_stdio;

fn frame(body: &str) -> Vec<u8> {
    format!("Content-Length: {}\r\n\r\n{}", body.as_bytes().len(), body).into_bytes()
}

#[test]
fn malformed_json_rpc_frames_never_panic_the_lsp() {
    let frames = [
        "",
        "{",
        "{}",
        "[]",
        "{\"jsonrpc\":null}",
        "{\"method\":\"textDocument/hover\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"textDocument/didOpen\",\"params\":{}}",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"textDocument/hover\",\"params\":{\"textDocument\":{\"uri\":\"file:///x.ae\"},\"position\":{\"line\":-1,\"character\":-1}}}",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"textDocument/semanticTokens/full\",\"params\":{\"textDocument\":{\"uri\":\"file:///nope.ae\"}}}",
        "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"textDocument/completion\",\"params\":{\"textDocument\":{\"uri\":\"file:///x.ae\"},\"position\":{\"line\":4294967295,\"character\":4294967295}}}",
        "\u{0}\u{1}\u{2}",
        "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"textDocument/didOpen\",\"params\":{\"textDocument\":{\"uri\":\"file:///b.ae\",\"version\":1,\"text\":\"fn main() {\"}}}",
    ];
    for body in frames {
        let mut reader = Cursor::new(frame(body));
        let mut output = Vec::new();
        let _ = serve_stdio(&mut reader, &mut output);
    }
}

#[test]
fn truncated_frames_never_panic_the_lsp() {
    // Content-Length promises more bytes than arrive: the loop must stop
    // cleanly (EOF) rather than panic or spin.
    let truncated = [
        b"Content-Length: 100\r\n\r\n{\"jsonrpc\":\"2.0\"}".to_vec(),
        b"Content-Length: 4\r\n\r\n\xff".to_vec(),
        b"Content-Length: abc\r\n\r\n{}".to_vec(),
        b"Content-Length: -1\r\n\r\n{}".to_vec(),
        b"Content-Length: 999999999999999999\r\n\r\n{}".to_vec(),
        b"X-Header: foo\r\n\r\n".to_vec(),
        b"\r\n\r\n".to_vec(),
    ];
    for bytes in truncated {
        let mut reader = Cursor::new(bytes);
        let mut output = Vec::new();
        let _ = serve_stdio(&mut reader, &mut output);
    }
}