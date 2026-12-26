//! Single source of truth for language feature stability gates (AE-重构方案 §6.2 R5).

/// Lifecycle state of a language or standard-library feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureStatus {
    /// Internal compiler flag only; not part of any user compatibility contract.
    Experimental,
    /// Requires explicit opt-in via `#[feature(name)]`.
    Unstable,
    /// Permanently supported since the given version.
    Stable { since: &'static str },
    /// Superseded; retained for backward compatibility.
    Deprecated {
        since: &'static str,
        replacement: &'static str,
    },
}

/// One registered feature gate entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeatureGate {
    pub name: &'static str,
    pub status: FeatureStatus,
}

/// Authoritative feature table.
pub const FEATURES: &[FeatureGate] = &[
    FeatureGate {
        name: "structured_imports",
        status: FeatureStatus::Stable { since: "2.0" },
    },
    FeatureGate {
        name: "generic_containers",
        status: FeatureStatus::Stable { since: "2.0" },
    },
    FeatureGate {
        name: "associated_types",
        status: FeatureStatus::Stable { since: "2.0" },
    },
    FeatureGate {
        name: "defer_stmt",
        status: FeatureStatus::Stable { since: "2.0" },
    },
    FeatureGate {
        name: "string_interpolation",
        status: FeatureStatus::Stable { since: "2.0" },
    },
    FeatureGate {
        name: "non_exhaustive",
        status: FeatureStatus::Stable { since: "2.0" },
    },
    FeatureGate {
        name: "legacy_preset_results",
        status: FeatureStatus::Deprecated {
            since: "2.0",
            replacement: "Result[T, E]",
        },
    },
    FeatureGate {
        name: "async_await",
        status: FeatureStatus::Experimental,
    },
];

pub fn lookup_feature(name: &str) -> Option<&'static FeatureGate> {
    FEATURES.iter().find(|f| f.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feature_names_are_unique_and_lookup_works() {
        for (i, a) in FEATURES.iter().enumerate() {
            assert_eq!(lookup_feature(a.name), Some(a));
            for b in &FEATURES[i + 1..] {
                assert_ne!(a.name, b.name, "duplicate feature gate {}", a.name);
            }
        }
    }
}
