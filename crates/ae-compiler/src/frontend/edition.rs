//! Language editions (M8.1.02 / roadmap D3).
//!
//! An edition is the grammar a package is written against. The 1.0 edition is
//! `2026`: it accepts only the canonical `Vec[T]`/`Map[K, V]` container
//! spellings. Editions `0.1`/`0.2` keep the lowercase `vec[T]`/`map[K, V]`
//! forms for migration; a lowercase spelling in a 2026 package is a
//! compile-time diagnostic pointing at `ae fix --migrate`.

/// The parser-facing edition. `Legacy` covers 0.1 and 0.2 (the two shipped
/// pre-1.0 editions differ in nothing the frontend observes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]

pub enum Edition {
    #[default]
    Legacy,
    E2026,
}

impl Edition {
    /// Parse the `package.edition` spelling. `None` means the toolchain does
    /// not know this edition; `src/package.rs` produces the user-facing error.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "0.1" | "0.2" => Some(Self::Legacy),
            "2026" => Some(Self::E2026),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Legacy => "0.2",
            Self::E2026 => "2026",
        }
    }

    /// The 1.0 grammar accepts only the canonical container spellings.
    pub fn requires_canonical_containers(self) -> bool {
        matches!(self, Self::E2026)
    }
}
