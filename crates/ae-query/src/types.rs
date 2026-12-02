//! Core query identifiers, error types, and result summaries.

use std::fmt;

use ae_span::Diagnostic;
use ae_syntax::declaration::Declaration;

use crate::fingerprint::Fingerprint;

/// Unique identifier for a source file in [`crate::QueryDb`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub u32);

/// Monotonically increasing database revision number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Revision(pub u64);

/// Discriminant for queries tracked by [`crate::QueryDb`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum QueryKind {
    SourceInput,
    ParseFile,
    PublicInterfaceFingerprint,
    CheckFile,
    /// Per-function edges: each function whose type spellings name a public
    /// declaration of an imported file records that file (M5.3.02).
    FunctionDependencies,
}

impl QueryKind {
    pub(crate) fn to_tag(self) -> u8 {
        match self {
            Self::SourceInput => 1,
            Self::ParseFile => 2,
            Self::PublicInterfaceFingerprint => 3,
            Self::CheckFile => 4,
            Self::FunctionDependencies => 5,
        }
    }

    pub(crate) fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            1 => Some(Self::SourceInput),
            2 => Some(Self::ParseFile),
            3 => Some(Self::PublicInterfaceFingerprint),
            4 => Some(Self::CheckFile),
            5 => Some(Self::FunctionDependencies),
            _ => None,
        }
    }
}

/// Unique key identifying a query invocation for a specific [`FileId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct QueryKey {
    pub kind: QueryKind,
    pub file: FileId,
}

/// Errors returned by [`crate::QueryDb`] operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryError {
    /// The requested [`FileId`] has not been registered via `set_source`.
    UnknownFile(FileId),
    /// An I/O operation failed while saving or loading the on-disk cache.
    Io(String),
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownFile(file) => write!(f, "unknown file id {}", file.0),
            Self::Io(message) => write!(f, "query cache I/O error: {message}"),
        }
    }
}

impl std::error::Error for QueryError {}

/// Execution counters across query kinds for observability and testing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueryStats {
    pub parse_executions: u64,
    pub interface_executions: u64,
    pub check_executions: u64,
    pub function_executions: u64,
}

/// Incremental query efficiency metrics tracked by [`crate::QueryDb`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueryMetrics {
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub early_cutoffs: u64,
    pub recomputations: u64,
}

/// Result of parsing a single source file via `ae_syntax`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParseSummary {
    pub file: FileId,
    pub path: String,
    pub imports: Vec<String>,
    pub declarations: Vec<Declaration>,
    pub diagnostics: Vec<Diagnostic>,
    pub fingerprint: Fingerprint,
}

/// Result of checking a file against its own AST and imported public interfaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckSummary {
    pub file: FileId,
    pub declaration_count: usize,
    pub diagnostic_count: usize,
    pub imported_interfaces: Vec<(FileId, Fingerprint)>,
    pub fingerprint: Fingerprint,
}

/// One function's direct dependency edges: the imported files whose public
/// declarations its parameter/return type spellings name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionDependencySummary {
    pub file: FileId,
    /// (function name, imported files referenced), sorted deterministically.
    pub edges: Vec<(String, Vec<FileId>)>,
    pub fingerprint: Fingerprint,
}
