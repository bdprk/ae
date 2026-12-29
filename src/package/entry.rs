use super::*;

pub(crate) fn entry_path(input: &Path) -> Result<PackageEntry, String> {
    entry_path_with(input, EntryOptions::default())
}

pub(crate) fn entry_path_with(input: &Path, options: EntryOptions) -> Result<PackageEntry, String> {
    entry_path_inner(input, false, options)
}

/// `refresh_registry` re-resolves `registry` dependencies from their
/// directories instead of honoring an existing lock pin; `ae update` uses it,
/// while check/run/build keep the locked archive path and checksum.
pub(crate) fn entry_path_inner(input: &Path, refresh_registry: bool, options: EntryOptions) -> Result<PackageEntry, String> {
    let Some(manifest) = manifest_path(input) else {
        return Ok(PackageEntry { path: input.to_owned(), imports: Default::default(), lock: None });
    };
    let package = read_manifest(&manifest)?;
    let edition = ae_compiler::frontend::Edition::parse(&package.edition)
        .ok_or_else(|| format!("package.edition is not supported; this toolchain accepts: {}", SUPPORTED_EDITIONS.join(", ")))?;
    let lock_path = manifest.with_file_name("ae.lock");
    let mut graph = PathGraph {
        lock_path: Some(lock_path.clone()),
        refresh_registry,
        include_dev: options.dev,
        offline: options.offline,
        ..PathGraph::default()
    };
    let has_lock = lock_path.try_exists().map_err(|error| format!("{}: {error}", lock_path.display()))?;
    let has_deps = !package.dependencies.is_empty() || (options.dev && !package.dev_dependencies.is_empty());
    if !has_deps && !has_lock {
        // No dependency graph to visit, but the root package still carries the
        // grammar edition the parser must use for its own sources.
        let canonical = manifest.canonicalize().map_err(|error| format!("{}: {error}", manifest.display()))?;
        let mut imports = ae_compiler::frontend::PackageImports::new();
        if package.forbid_unsafe { imports.forbid_unsafe(canonical.with_file_name("src")); }
        imports.insert_package(canonical.with_file_name("src"), Default::default(), edition);
        return Ok(PackageEntry { path: manifest.with_file_name("src").join("main.ae"), imports, lock: None });
    }
    graph.visit(&manifest)?;
    let lock = Some(PackageLock {
        path: lock_path,
        manifests: graph.manifests,
        archive_lines: graph.archive_lines,
        extracted_roots: graph.extracted_roots,
    });
    Ok(PackageEntry { path: manifest.with_file_name("src").join("main.ae"), imports: graph.imports, lock })
}
