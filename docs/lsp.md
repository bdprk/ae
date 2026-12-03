# AE Language Server (`ae-lsp`)

AE includes a modular, zero-dependency Language Server implementation in [`crates/ae-lsp`](../crates/ae-lsp/src/lib.rs). The crate is compiled with `#![forbid(unsafe_code)]`, depends only on internal compiler crates (`ae-span`, `ae-syntax`, `ae-query`), and provides its own RFC 8259 JSON parser/serializer, `Content-Length` stdio framing, UTF-16 position mapping, and an incremental query-backed [`LspSession`](../crates/ae-lsp/src/session.rs).

## Supported LSP Methods

`LspSession::handle_request` routes JSON-RPC 2.0 requests (and returns `-32601` for unknown methods or `-32602` for invalid parameters):

| Method | Description |
| --- | --- |
| `initialize` | Returns `InitializeResult` with `serverInfo` (`ae-lsp`) and server capabilities (`textDocumentSync` with `openClose: true` and `change: 2`, `documentSymbolProvider`, `hoverProvider`, `definitionProvider`, `referencesProvider`, `completionProvider`, `renameProvider` with `prepareProvider: true`, `workspaceSymbolProvider`, `documentFormattingProvider`). |
| `shutdown` | Acknowledges server shutdown with a `null` result. |
| `textDocument/documentSymbol` | Returns top-level symbols (`struct`, `enum`, `fn`, etc.) for an open document. |
| `textDocument/hover` | Returns hover information for the identifier or built-in under the cursor. |
| `textDocument/definition` | Resolves jump-to-definition locations within an open document. |
| `textDocument/references` | Finds symbol references within an open document (honoring `includeDeclaration`). |
| `textDocument/completion` | Provides identifier, keyword, and member completion items at a position. |
| `textDocument/prepareRename` | Validates whether the token at the cursor is a renameable identifier and returns its range (or `null`). |
| `textDocument/rename` | Computes a `WorkspaceEdit` renaming a symbol within an open document while skipping comments and string literals. |
| `textDocument/formatting` | Normalizes line endings to `\n`, strips trailing line whitespace, and ensures a single trailing newline as a single `TextEdit` (or `[]` if already clean). |
| `workspace/symbol` | Searches symbols across all open documents in the workspace. |

Document synchronization (`did_open`, `did_change`, `did_close`), import graph registration (`register_import`), diagnostics (`diagnostics`), and cooperative cancellation (`CancelToken`) are managed through `LspSession`.

## Architecture

### Incremental `QueryDb` Early-Cutoff

`LspSession` stores open documents by URI and maps each to a `FileId` inside [`ae_query::QueryDb`](../crates/ae-query/src/lib.rs):

- `did_open` and `did_change` update document text and push the new source into `QueryDb::set_source`.
- `register_import` records directed module dependency edges between files.
- `diagnostics` runs `parse_file`, `check_file`, and `public_interface_fingerprint`. When an edit preserves a module's public interface fingerprint, `QueryDb` cuts off downstream invalidation so importing files do not need to be re-checked unnecessarily.
- Query execution statistics (`QueryStats`) and per-file recomputation counts (`recompute_count`) are exposed for testing and diagnostics.

### UTF-16 Surrogate Pair and CRLF Position Mapping

LSP positions use zero-based `(line, character)` coordinates where `character` counts UTF-16 code units. [`LineIndex`](../crates/ae-lsp/src/position.rs) precomputes `\n` line-start byte offsets for $O(\log L)$ conversion between UTF-8 byte offsets and LSP `Position`/`Range` values:

- **CRLF handling**: `line_end` strips a preceding `\r` before `\n` so `\r\n` line endings do not leak into column calculations or end-of-line clamping.
- **Surrogate pairs**: Non-BMP characters (such as emoji) count as 2 UTF-16 code units (`char::len_utf16`). Offsets or positions landing inside a multi-byte UTF-8 sequence or surrogate pair floor cleanly to the character's starting boundary.

### `Content-Length` Stdio JSON-RPC Framing

[`transport.rs`](../crates/ae-lsp/src/transport.rs) implements the LSP Base Protocol framing without external dependencies:

- `read_lsp_message<R: BufRead>` reads `\r\n`-terminated headers (with an 8192-byte per-line cap), parses `Content-Length` case-insensitively while ignoring extra headers (such as `Content-Type`), reads the exact UTF-8 byte length of the JSON-RPC body, returns `Ok(None)` on a clean EOF between messages, and reports structured `TransportError` variants on truncated or malformed frames.
- `write_lsp_message<W: Write>` writes `Content-Length: <utf8_byte_len>\r\n\r\n<body>` and flushes the stream.

## Running the Standalone Server

Build the standalone `ae-lsp` stdio server binary:

```sh
cargo build --bin ae-lsp --locked
```

Launch the server directly (or via `cargo run --bin ae-lsp --locked`):

```sh
./target/debug/ae-lsp
```

The binary reads `Content-Length`-framed JSON-RPC 2.0 messages from `stdin` and writes framed responses and `textDocument/publishDiagnostics` notifications to `stdout`, exiting with code `0` on a clean `exit` notification or EOF and code `1` (with an error message on `stderr`) if a transport framing or I/O error occurs.

## Design & Testing

`ae-lsp` is built with `#![forbid(unsafe_code)]` and zero third-party crate dependencies (including its own UTF-16-aware RFC 8259 JSON parser in [`json.rs`](../crates/ae-lsp/src/json.rs)).

Run the `ae-lsp` test suite, Clippy lints, and architecture checks with:

```sh
cargo test -p ae-lsp --locked
cargo clippy -p ae-lsp --all-targets --locked -- -D warnings
python scripts/arch_lint.py --check
```
