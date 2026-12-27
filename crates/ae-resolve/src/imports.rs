//! Import following: `use "path"` headers resolved against the file system
//! with a cycle guard. The CLI and the differential gate both use
//! [`load_module_transitive`] so they see the same import surface the
//! compiler's loader does, and [`resolve_with_imports`] limits visibility
//! to the imports' `pub` items under free names.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ae_syntax::Token;

use crate::module::{parse_module, parse_module_tokens, Module};
use crate::resolve::Resolution;

/// Load one module plus the transitive closure of its `use` targets, in
/// depth-first order, deduplicated by canonical path. Cycles are cut by the
/// visited set; the closure is capped at 64 files so a malformed project
/// cannot walk the disk forever.
pub fn load_module_transitive(path: &Path) -> Result<(Module, Vec<(String, Module)>), String> {
    let (module, imports, _) = load_tokenized_module(path)?;
    Ok((module, imports))
}

type TokenizedModule = (Module, Vec<(String, Module)>, Vec<Token>);

fn load_tokenized_module(path: &Path) -> Result<TokenizedModule, String> {
    let source = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let file = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
    let tokens = ae_syntax::lex_diagnostic(&source).map_err(|diagnostic| diagnostic.to_string())?;
    let module = parse_module_tokens(&file, &source, &tokens).map_err(|diagnostic| diagnostic.to_string())?;
    let mut visited: HashSet<PathBuf> = HashSet::new();
    if let Ok(canonical) = path.canonicalize() {
        visited.insert(canonical);
    }
    let mut imports = Vec::new();
    let base = path.parent().map(|parent| parent.to_path_buf()).unwrap_or_default();
    load_headers(&module, &base, &mut visited, &mut imports, 0)?;
    Ok((module, imports, tokens))
}

fn load_headers(
    module: &Module,
    base: &Path,
    visited: &mut HashSet<PathBuf>,
    imports: &mut Vec<(String, Module)>,
    depth: usize,
) -> Result<(), String> {
    if depth >= 64 {
        return Err("use headers nest more than 64 files deep".to_owned());
    }
    for use_path in &module.use_paths {
        let target = resolve_import_path(base, use_path);
        let canonical = target.canonicalize().map_err(|error| format!("{}: {error}", target.display()))?;
        if visited.contains(&canonical) {
            continue;
        }
        visited.insert(canonical);
        let source = std::fs::read_to_string(&target).map_err(|error| format!("{}: {error}", target.display()))?;
        let file = target.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| target.display().to_string());
        let imported = parse_module(&file, &source).map_err(|diagnostic| format!("{}: {diagnostic}", target.display()))?;
        let nested_base = target.parent().map(|parent| parent.to_path_buf()).unwrap_or_default();
        load_headers(&imported, &nested_base, visited, imports, depth + 1)?;
        imports.push((use_path.clone(), imported));
    }
    Ok(())
}

/// File-relative first; a `std/...` import falls back to the standard library
/// shipped with the compiler (`AE_STD` or the checkout/install layout), so the
/// resolver sees the same import surface as the compiler's loader.
///
/// Plan §5.1 compatibility: an std module merged into a higher-cohesion module
/// keeps its historical import path resolving through the same map the
/// compiler's loader embeds, so a frozen Edition 2026 source keeps resolving
/// identically in both passes — including the "loaded once" deduplication,
/// because the historical and current names canonicalize to one file.
fn resolve_import_path(base: &Path, use_path: &str) -> PathBuf {
    let relative = base.join(use_path);
    if relative.exists() {
        return relative;
    }
    if let Some(rest) = use_path.strip_prefix("std/") {
        // Discover installation roots only if local resolution fails, exactly
        // as the compiler's loader; per root, the direct file wins over the
        // historical-name map.
        let roots = local_std_root(base).into_iter().chain(standard_library_roots());
        for root in roots {
            let direct = root.join(rest);
            if direct.is_file() {
                return direct;
            }
            if let Some(mapped) = std_path_map().get(use_path) {
                let target = root.join(mapped);
                if target.is_file() {
                    return target;
                }
            }
        }
    }
    relative
}

/// The historical-name map embedded at build time from `spec/std-path-map.txt`
/// — the same file and the same parse as the compiler's loader; an empty map
/// is a no-op.
fn std_path_map() -> &'static std::collections::HashMap<String, String> {
    static MAP: std::sync::OnceLock<std::collections::HashMap<String, String>> = std::sync::OnceLock::new();
    MAP.get_or_init(|| {
        include_str!("../../../spec/std-path-map.txt")
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    return None;
                }
                let (old, new) = line.split_once("->")?;
                Some((old.trim().to_owned(), new.trim().to_owned()))
            })
            .collect()
    })
}

fn local_std_root(start: &Path) -> Option<PathBuf> {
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

fn standard_library_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(dir) = std::env::var_os("AE_STD") {
        let root = PathBuf::from(dir);
        if root.join("core").is_dir() {
            roots.push(root);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(start) = exe.parent()
        && let Some(root) = discover_std_root_from(start)
        && !roots.contains(&root)
    {
        roots.push(root);
    }
    if let Ok(cwd) = std::env::current_dir()
        && let Some(root) = discover_std_root_from(&cwd)
        && !roots.contains(&root)
    {
        roots.push(root);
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

/// Load and resolve in one call: the entry module plus everything its
/// headers pull in, `pub` items of the imports visible under free names.
pub fn load_and_resolve(path: &Path) -> Result<(Module, Resolution), String> {
    let (module, imports, tokens) = load_tokenized_module(path)?;
    let resolution = crate::resolve::resolve_with_tokens(&module, &imports, &tokens);
    Ok((module, resolution))
}

pub fn resolve_loaded(module: &Module, imports: &[(String, Module)]) -> Resolution {
    crate::resolve::resolve_with_imports(module, imports)
}
