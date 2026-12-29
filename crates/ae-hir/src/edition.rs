//! Language editions and the Edition normalization boundary (AE-重构方案 §6.1).
//!
//! All cross-edition syntax and surface-spelling differences are normalized at
//! the `ae-syntax` / `ae-hir` boundary. Downstream crates (`ae-mir`,
//! `ae-codegen-c`, `ae-codegen-wasm`) must never inspect [`Edition`].

/// Supported AE language editions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Edition {
    /// Both pre-1.0 editions accept lowercase container spellings.
    Legacy,
    /// Frozen 1.0.x surface (`use "std/std/fs.ae"`, preset `*Result` enums).
    #[default]
    E2026,
    /// Target 2.0 surface (structured `use std::fs`, minimal prelude, unified `Result[T, E]`).
    E2027,
}

impl Edition {
    pub const SUPPORTED: &[&str] = &["0.1", "0.2", "2026", "2027"];

    pub fn requires_canonical_containers(self) -> bool {
        self != Self::Legacy
    }

    pub fn name(self) -> &'static str {
        self.as_str()
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "0.1" | "0.2" => Some(Self::Legacy),
            "2026" => Some(Self::E2026),
            "2027" => Some(Self::E2027),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Legacy => "0.2",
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
        let Some((layer, path)) = trimmed.strip_prefix("std/").and_then(|s| s.split_once('/')) else {
            return trimmed.to_owned();
        };
        let layer = match layer {
            "std" => "os",
            "core" | "alloc" | "net" => layer,
            "os" if path == "sys.ae" => "os",
            _ => return trimmed.to_owned(),
        };
        let stem = path.strip_suffix(".ae").unwrap_or(path);
        let normalized = format!("std::{layer}::{}", stem.replace('/', "::"));
        // Keep the quoted spelling for non-identifier segments, reserved
        // words and paths that would resolve to a different physical file.
        let header = format!("use {normalized};");
        if let Ok(tokens) = ae_syntax::lex(&header)
            && let Ok(parsed) = ae_syntax::module::parse_use_headers("", &header, &tokens)
            && parsed.paths == [trimmed]
        {
            return normalized;
        }
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edition_roundtrips_and_normalizes_legacy_std_paths() {
        for old in ["0.1", "0.2"] {
            assert_eq!(Edition::parse(old), Some(Edition::Legacy));
        }
        assert!(!Edition::Legacy.requires_canonical_containers());
        assert!(Edition::E2026.requires_canonical_containers());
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
