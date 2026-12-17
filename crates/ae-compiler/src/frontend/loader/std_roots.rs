use std::path::{Path, PathBuf};

pub(super) fn local_std_root(start: &Path) -> Option<PathBuf> {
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
pub(super) fn standard_library_roots() -> Vec<PathBuf> {
    static EXE_STD_ROOT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    static CWD_STD_ROOT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let mut roots = Vec::with_capacity(2);
    if let Some(dir) = std::env::var_os("AE_STD") {
        let root = PathBuf::from(dir);
        if root.join("core").is_dir() {
            roots.push(root);
        }
    }
    let exe_root = EXE_STD_ROOT.get_or_init(|| discover_std_root_from(std::env::current_exe().ok()?.parent()?));
    let cwd_root = CWD_STD_ROOT.get_or_init(|| discover_std_root_from(&std::env::current_dir().ok()?));
    for root in exe_root.iter().chain(cwd_root.iter()) {
        if !roots.contains(root) {
            roots.push(root.clone());
        }
    }
    roots
}

pub(super) fn discover_std_root_from(start: &Path) -> Option<PathBuf> {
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
