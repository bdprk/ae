//! Language editions and the Edition normalization boundary (AE-重构方案 §6.1).
//!
//! All cross-edition syntax and surface-spelling differences are normalized at
//! the `ae-syntax` / `ae-hir` boundary. Downstream crates (`ae-mir`,
//! `ae-codegen-c`, `ae-codegen-wasm`) must never inspect [`Edition`].

/// Supported AE language editions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Edition {
    /// Frozen 1.0.x surface (`use "std/std/fs.ae"`, preset `*Result` enums).
    E2026,
    /// Target 2.0 surface (structured `use std::fs`, minimal prelude, unified `Result[T, E]`).
    E2027,
}

impl Default for Edition {
    fn default() -> Self {
        Self::E2026
    }
}

impl Edition {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "2026" => Some(Self::E2026),
            "2027" => Some(Self::E2027),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::E2026 => "2026",
            Self::E2027 => "2027",
        }
    }

    /// Normalize a legacy Edition 2026 string import path into its structured
    /// Edition 2027 module path when applicable.
    pub fn normalize_import_path(self, raw: &str) -> String {
        if self == Self::E2027 {
            return raw.to_owned();
        }
        let trimmed = raw.trim().trim_matches('"');
        if let Some(rest) = trimmed.strip_prefix("std/std/") {
            let stem = rest.strip_suffix(".ae").unwrap_or(rest);
            return format!("std::os::{stem}");
        }
        if let Some(rest) = trimmed.strip_prefix("std/core/") {
            let stem = rest.strip_suffix(".ae").unwrap_or(rest);
            return format!("std::core::{stem}");
        }
        if let Some(rest) = trimmed.strip_prefix("std/alloc/") {
            let stem = rest.strip_suffix(".ae").unwrap_or(rest);
            return format!("std::alloc::{stem}");
        }
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edition_roundtrips_and_normalizes_legacy_std_paths() {
        assert_eq!(Edition::parse("2026"), Some(Edition::E2026));
        assert_eq!(Edition::parse("2027"), Some(Edition::E2027));
        assert_eq!(Edition::parse("2099"), None);
        assert_eq!(
            Edition::E2026.normalize_import_path("std/std/fs.ae"),
            "std::os::fs"
        );
        assert_eq!(
            Edition::E2027.normalize_import_path("std::os::fs"),
            "std::os::fs"
        );
    }
}
