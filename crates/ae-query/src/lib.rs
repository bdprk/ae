//! Incremental pull-based query engine for AE.
//!
//! Provides Salsa-style memoized queries with automatic dependency edge
//! recording, early cutoff via public-interface fingerprinting, and atomic
//! on-disk cache persistence.

#![forbid(unsafe_code)]

mod cache;
mod db;
mod fingerprint;
mod interface;
mod queries;
mod types;

pub use cache::CacheLoadStatus;
pub use db::QueryDb;
pub use interface::fingerprint_public_declarations;
pub use fingerprint::{Fingerprint, FingerprintHasher};
pub use types::{
    CheckSummary, FileId, FunctionDependencySummary, ParseSummary, QueryError, QueryKey,
    QueryKind, QueryMetrics, QueryStats, Revision,
};
