//! Modular LSP foundation for AE backed by `ae-query`.
//!
//! Provides an RFC 8259 JSON parser/serializer with UTF-16 surrogate pair
//! support, exact UTF-8 byte offset <-> LSP UTF-16 `(line, character)`
//! conversion, and an incremental [`LspSession`] over [`ae_query::QueryDb`].

#![forbid(unsafe_code)]

pub mod complete;
pub mod json;
pub mod nav;
pub mod position;
pub mod refactor;
pub mod session;
mod session_types;
pub mod symbols;

pub use complete::{completion_at_position, references_at_position};
pub use json::{JsonError, JsonErrorKind, JsonValue};
pub use nav::{definition_at_position, extract_identifier_at, hover_at_position};
pub use position::{LineIndex, Position, Range};
pub use refactor::{
    is_valid_identifier_name, prepare_rename_json, rename_json, workspace_symbols_json,
};
pub use session::{
    CancelToken, LspDiagnostic, LspDocumentSymbol, LspSession, LspSymbolKind, SessionError,
    TextDocumentContentChangeEvent,
};
pub use symbols::symbols_to_lsp_json;
