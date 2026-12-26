use super::*;

/// Scans every registry directory that declared `alias` for
/// `<alias>-<version>.aepkg` files.
pub(in super::super) fn scan_directory_candidates(alias: &str, registries: &[PathBuf]) -> Result<Vec<RegistrySelection>, String> {
    let prefix = format!("{alias}-");
    let mut candidates: Vec<RegistrySelection> = Vec::new();
    for registry in registries {
        let entries = fs::read_dir(registry)
            .map_err(|error| format!("{}: {error}", registry.display()))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("{}: {error}", registry.display()))?;
            let file_type = entry.file_type().map_err(|error| format!("{}: {error}", entry.path().display()))?;
            if !file_type.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(rest) = name.strip_prefix(&prefix) else { continue };
            let Some(version_text) = rest.strip_suffix(".aepkg") else { continue };
            let Some(version) = Version::parse(version_text, false) else { continue };
            candidates.push(RegistrySelection {
                version,
                archive_path: entry.path(),
                archive: RegistryArchive::Local,
            });
        }
    }
    candidates.sort_by(|a, b| a.version.cmp(&b.version).then_with(|| a.archive_path.cmp(&b.archive_path)));
    Ok(candidates)
}

pub(super) fn registry_archive_url(base: &str, file: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), file)
}

/// Fetches `<base>/<alias>.index` and turns each line into a candidate whose
/// archive will be downloaded into the package cache on selection.
pub(super) fn scan_http_candidates(alias: &str, base: &str) -> Result<Vec<RegistrySelection>, String> {
    let index_url = format!("{}/{alias}.index", base.trim_end_matches('/'));
    let body = http::get(&index_url)
        .map_err(|error| format!("registry index {index_url}: {error}"))?;
    let text = String::from_utf8(body)
        .map_err(|_| format!("registry index {index_url} is not valid UTF-8"))?;
    let entries = parse_registry_index(alias, &index_url, &text)?;
    Ok(entries.into_iter().map(|entry| RegistrySelection {
        version: entry.version,
        archive_path: crate::cache::cache_root()
            .join("packages")
            .join(default_archive_file(alias, entry.version)),
        archive: RegistryArchive::Http {
            url: registry_archive_url(base, &entry.file),
            sha256: entry.sha256,
        },
    }).collect())
}

/// The distinct candidates every named registry location offers for `alias`,
/// in version order (the first location wins when two registries carry the
/// same version). Offline mode rejects an HTTP registry before any request.
pub(super) fn scan_registry_candidates(alias: &str, registries: &[RegistryLocation], offline: bool) -> Result<Vec<RegistrySelection>, String> {
    let mut candidates = Vec::new();
    for registry in registries {
        match registry {
            RegistryLocation::Directory(directory) => {
                candidates.extend(scan_directory_candidates(alias, std::slice::from_ref(directory))?);
            }
            RegistryLocation::Http(base) => {
                if offline {
                    return Err(offline_registry_error(base));
                }
                candidates.extend(scan_http_candidates(alias, base)?);
            }
        }
    }
    candidates.sort_by(|a, b| a.version.cmp(&b.version).then_with(|| a.archive_path.cmp(&b.archive_path)));
    candidates.dedup_by(|a, b| a.version == b.version);
    Ok(candidates)
}

/// Reads `<MANIFEST>` out of an archive in memory, so resolution can inspect a
/// candidate's requirements before extraction commits to it.
pub(super) fn manifest_from_archive(package: &str, archive_path: &Path, bytes: &[u8]) -> Result<Manifest, String> {
    let entries = parse_archive_entries(package, archive_path, bytes)?;
    let (_, data) = entries.iter()
        .find(|(path, _)| path.as_path() == Path::new(MANIFEST))
        .ok_or_else(|| format!("cached package '{package}' archive {} is missing {MANIFEST}", archive_path.display()))?;
    let source = std::str::from_utf8(data).map_err(|_| {
        format!("cached package '{package}' archive {} has a non-UTF-8 {MANIFEST}", archive_path.display())
    })?;
    parse_manifest_str(archive_path, source)
}

/// Computes the registry version for every alias: walk the graph, collect all
/// requirements per alias, then select the minimum candidate satisfying all of
/// them. Repeat until the selections stop moving.
pub(in super::super) fn resolve_registry_plan(
    root: &Path,
    lock_path: Option<&Path>,
    refresh_registry: bool,
    include_dev: bool,
    offline: bool,
) -> Result<std::collections::HashMap<String, RegistrySelection>, String> {
    let lock_archives = match lock_path {
        Some(path) if path.try_exists().map_err(|error| format!("{}: {error}", path.display()))? => {
            match parse_lock_archives(path) {
                Ok(entries) => entries,
                // `ae update` rewrites the lock from scratch, so a stale or
                // malformed pin must not block re-resolution. Archive-only
                // dependencies will still report the missing entry.
                Err(_) if refresh_registry => Vec::new(),
                Err(error) => return Err(error),
            }
        }
        _ => Vec::new(),
    };
    let lock_base = lock_path
        .and_then(Path::parent)
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf();
    let mut selections = std::collections::HashMap::new();
    for _ in 0..64 {
        let mut pass = RegistryPass::new(&lock_archives, refresh_registry, include_dev, offline, lock_base.clone(), &selections);
        pass.walk_path(root)?;
        let (next, changed) = pass.recompute(&selections)?;
        if !changed {
            return Ok(next);
        }
        selections = next;
    }
    Err(format!("{}: registry dependency resolution did not converge after 64 passes", root.display()))
}
