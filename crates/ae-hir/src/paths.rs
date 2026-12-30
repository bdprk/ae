//! File-relative and standard-library resolution shared by the resolver and driver.
use std::path::{Path, PathBuf};

pub(crate) fn local_std_root(start: &Path) -> Option<PathBuf> {
    let mut current = Some(start);
    for _ in 0..8 {
        let dir = current?;
        let package_root = dir.join("Cargo.toml").is_file() || dir.join("ae.toml").is_file();
        if package_root {
            if dir.join("std/core").is_dir() {
                return Some(dir.join("std"));
            }
            if dir.join("ae/std/core").is_dir() {
                return Some(dir.join("ae/std"));
            }
        }
        current = dir.parent();
    }
    None
}

/// Standard-library roots, in lookup order: `AE_STD` (the directory that
/// contains `core/`), the install/repository layout discovered from the
/// running compiler binary, then the current working tree as a development
/// fallback. A compiler shipped as `<prefix>/bin/ae` finds
/// `<prefix>/std/core`; a checkout build under `_cache/...` finds `ae/std/core`.
pub(crate) fn standard_library_roots() -> Vec<PathBuf> {
    static EXE_STD_ROOT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    static CWD_STD_ROOT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let mut roots = Vec::with_capacity(2);
    if let Some(dir) = std::env::var_os("AE_STD") {
        let root = PathBuf::from(dir);
        if root.join("core").is_dir() {
            roots.push(root);
        }
    }
    let exe_root = EXE_STD_ROOT
        .get_or_init(|| discover_std_root_from(std::env::current_exe().ok()?.parent()?));
    let cwd_root =
        CWD_STD_ROOT.get_or_init(|| discover_std_root_from(&std::env::current_dir().ok()?));
    for root in exe_root.iter().chain(cwd_root.iter()) {
        if !roots.contains(root) {
            roots.push(root.clone());
        }
    }
    roots
}

fn discover_std_root_from(start: &Path) -> Option<PathBuf> {
    let mut current = Some(start.to_path_buf());
    for _ in 0..8 {
        let dir = current?;
        if dir.join("std/core").is_dir() {
            return Some(dir.join("std"));
        }
        if dir.join("ae/std/core").is_dir() {
            return Some(dir.join("ae/std"));
        }
        current = dir.parent().map(Path::to_path_buf);
    }
    None
}

/// Plan §5.1 compatibility: a std module merged into a higher-cohesion module
/// keeps its historical import path resolving through this map, so frozen
/// Edition 2026 sources (which may not be modified) never break. Embedded at
/// build time from `spec/std-path-map.txt`; an empty map is a no-op.
fn parse_std_path_map(text: &str) -> std::collections::HashMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let (old, new) = line.split_once("->")?;
            Some((old.trim().to_owned(), new.trim().to_owned()))
        })
        .collect()
}

fn std_path_map() -> &'static std::collections::HashMap<String, String> {
    static MAP: std::sync::OnceLock<std::collections::HashMap<String, String>> =
        std::sync::OnceLock::new();
    MAP.get_or_init(|| parse_std_path_map(include_str!("../../../spec/std-path-map.txt")))
}

// Search each checkout as a unit. An installation that still ships an old
// module must not take precedence over the project's replacement for it.
fn resolve_std_import(import: &str, roots: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let rest = import.strip_prefix("std/")?;
    for root in roots {
        let direct = root.join(rest);
        if direct.is_file() {
            return Some(direct);
        }
        if let Some(mapped) = std_path_map().get(import) {
            let target = root.join(mapped);
            if target.is_file() {
                return Some(target);
            }
        } else if let Some(module) = rest.strip_prefix("std/") {
            // Structured std::os imports use the historical std/std spelling.
            // Newly consolidated modules have no entry in the redirect table.
            let target = root.join("os").join(module);
            if target.is_file() {
                return Some(target);
            }
        }
    }
    None
}

/// Resolve relative paths first, then search each std root with its redirects.
pub fn resolve_import_path(base: &Path, import: &str) -> PathBuf {
    let relative = base.join(import);
    if relative.exists() {
        return relative;
    }
    // Earlier migrations emitted paths such as ../../std/std/sync/cancel.ae.
    // Only redirect inside the referenced library, never to another checkout.
    if import.starts_with("../") || import.starts_with("./") {
        let mut dir = base.to_path_buf();
        let mut rest = import;
        while let Some((head, tail)) = rest.split_once('/') {
            match head {
                ".." | "." => dir.push(head),
                _ => break,
            }
            rest = tail;
        }
        if let Some(mapped) = std_path_map().get(rest) {
            let target = dir.join("std").join(mapped);
            if target.is_file() {
                return target;
            }
        }
    }
    if import.starts_with("std/") {
        let roots = local_std_root(base)
            .into_iter()
            .chain(std::iter::once_with(standard_library_roots).flatten());
        if let Some(path) = resolve_std_import(import, roots) {
            return path;
        }
    }
    relative
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn std_root_discovery_walks_from_a_nested_build_directory() {
        let base = std::env::temp_dir().join(format!("ae-std-root-{}", std::process::id()));
        let nested = base.join("target").join("debug").join("deps");
        std::fs::create_dir_all(base.join("std").join("core")).unwrap();
        std::fs::create_dir_all(&nested).unwrap();

        assert_eq!(discover_std_root_from(&nested), Some(base.join("std")));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn std_path_map_parses_comments_mappings_and_blanks() {
        let map = parse_std_path_map(
            "# comment\n\
         \n\
         std/std/base64.ae -> core/text/base64.ae\n\
           std/std/csv.ae -> core/text/csv.ae  \n\
         no-arrow line\n",
        );
        assert_eq!(map.len(), 2);
        assert_eq!(
            map.get("std/std/base64.ae").map(String::as_str),
            Some("core/text/base64.ae")
        );
        assert_eq!(
            map.get("std/std/csv.ae").map(String::as_str),
            Some("core/text/csv.ae")
        );
    }

    #[test]
    fn structured_os_imports_can_name_consolidated_modules() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std");
        for module in ["format", "codec", "uuid"] {
            let import = format!("std/std/{module}.ae");
            let resolved = resolve_std_import(&import, [root.clone()]).unwrap();
            assert_eq!(resolved, root.join("os").join(format!("{module}.ae")));
        }
    }

    #[test]
    fn historical_std_imports_resolve_to_current_modules() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let file = root.join("examples/main.ae");
        for (old, target) in std_path_map() {
            let expected = root.join("std").join(target);
            assert!(expected.is_file(), "{old} points to missing {target}");
            let resolved = resolve_import_path(file.parent().unwrap(), old);
            assert_eq!(resolved, expected, "historical import {old}");
        }
    }

    #[test]
    fn local_redirect_precedes_external_copy_but_never_shadows_local_file() {
        let base = std::env::temp_dir().join(format!("ae-redirect-{}", std::process::id()));
        let roots = [base.join("local"), base.join("external")];
        let old = "std/std/mcp_http.ae";
        let direct = roots[0].join("std/mcp_http.ae");
        let merged = roots[0].join("os/tool.ae");
        std::fs::create_dir_all(roots[0].join("os")).unwrap();
        for root in &roots {
            std::fs::create_dir_all(root.join("std")).unwrap();
        }
        std::fs::write(&merged, "").unwrap();
        std::fs::write(roots[1].join("std/mcp_http.ae"), "").unwrap();
        assert_eq!(resolve_std_import(old, roots.clone()), Some(merged));
        std::fs::write(&direct, "").unwrap();
        assert_eq!(resolve_std_import(old, roots), Some(direct));
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn relative_migration_paths_stay_in_the_referenced_tree() {
        let base = std::env::temp_dir().join(format!("ae-relative-{}", std::process::id()));
        let src = base.join("src");
        let merged = base.join("std/os/sync.ae");
        let old = "../std/std/sync/cancel.ae";
        std::fs::create_dir_all(&src).unwrap();
        assert_eq!(resolve_import_path(&src, old), src.join(old));
        std::fs::create_dir_all(merged.parent().unwrap()).unwrap();
        std::fs::write(&merged, "").unwrap();
        assert_eq!(resolve_import_path(&src, old).canonicalize().unwrap(), merged.canonicalize().unwrap());
        std::fs::create_dir_all(src.join(old).parent().unwrap()).unwrap();
        std::fs::write(src.join(old), "").unwrap();
        assert_eq!(resolve_import_path(&src, old), src.join(old));
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_package_manifest_selects_the_checkout_std_tree() {
        let base = std::env::temp_dir().join(format!("ae-local-std-{}", std::process::id()));
        let package = base.join("checkout");
        let nested = package.join("tests").join("run");
        std::fs::create_dir_all(package.join("std").join("core")).unwrap();
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(package.join("Cargo.toml"), "").unwrap();

        assert_eq!(local_std_root(&nested), Some(package.join("std")));

        let _ = std::fs::remove_dir_all(base);
    }
}
