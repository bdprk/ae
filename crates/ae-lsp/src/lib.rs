//! Modular LSP foundation for AE backed by `ae-query`.
//!
//! Provides an RFC 8259 JSON parser/serializer with UTF-16 surrogate pair
//! support, exact UTF-8 byte offset <-> LSP UTF-16 `(line, character)`
//! conversion, and an incremental [`LspSession`] over [`ae_query::QueryDb`].

#![forbid(unsafe_code)]

pub mod actions;
pub mod complete;
pub mod json;
pub mod lifecycle;
pub mod nav;
pub mod position;
pub mod refactor;
pub mod server;
pub mod session;
mod session_types;
pub mod symbols;
pub mod transport;

pub use actions::{code_actions_for_document, signature_help_at_position};
pub use complete::{completion_at_position, references_at_position};
pub use json::{JsonError, JsonErrorKind, JsonValue};
pub use lifecycle::{format_document_text, formatting_edits_json, initialize_result_json};
pub use nav::{definition_at_position, extract_identifier_at, hover_at_position};
pub use position::{LineIndex, Position, Range};
pub use refactor::{
    is_valid_identifier_name, prepare_rename_json, rename_json, workspace_symbols_json,
};
pub use server::{ServerStats, serve_stdio, serve_stdio_with_provider};
pub use session::{
    CancelToken, LspDiagnostic, LspDocumentSymbol, LspSession, LspSymbolKind, SessionError,
    TextDocumentContentChangeEvent,
};
pub use symbols::symbols_to_lsp_json;
pub use transport::{TransportError, read_lsp_message, write_lsp_message};
