use std::fs;
use std::path::{Path, PathBuf};

use super::graph::resolve_recorded_path;
use super::http;
use super::lock::{is_valid_sha256_hex, parse_archive_entries, parse_lock_archives, verify_cached_archive, ArchiveLockEntry};
use super::manifest::{dependency_specs, merge_dev_dependencies, parse_manifest_str, read_manifest, Manifest, Requirement, Version};
use super::MANIFEST;

/// Resolves a dependency `registry` directory against the declaring
/// manifest's directory: relative values name a directory beside the
/// manifest, absolute values are used as given.
pub(super) fn registry_directory(manifest: &Path, registry: &str) -> Result<PathBuf, String> {
    let registry = Path::new(registry);
    let directory = if registry.is_absolute() {
        registry.to_path_buf()
    } else {
        manifest.parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .join(registry)
    };
    directory.canonicalize().map_err(|error| format!("{}: {error}", directory.display()))
}

/// A registry source named by a dependency edge: a local directory carrying
/// `<alias>-<version>.aepkg` files, or the base URL of a static HTTP index.
#[derive(Clone, Debug, PartialEq, Eq)]
enum RegistryLocation {
    Directory(PathBuf),
    Http(String),
}

impl RegistryLocation {
    fn missing_description(&self, alias: &str) -> String {
        match self {
            RegistryLocation::Directory(directory) => {
                format!("{alias}-<version>.aepkg in {}", directory.display())
            }
            RegistryLocation::Http(base) => format!("a matching {alias} entry in {base}/{alias}.index"),
        }
    }
}

/// The diagnostic for a registry fetch attempted under `--offline`: the
/// contract is that the command never opens a socket; an online `ae update`
/// populates the verified cache this command can then read.
fn offline_registry_error(registry: &str) -> String {
    format!("offline mode: registry '{registry}' is not cached; run ae update without --offline")
}

fn registry_location(manifest: &Path, registry: &str) -> Result<RegistryLocation, String> {
    if registry.starts_with("https://") {
        return Err(format!(
            "{}: dependency registry '{registry}' uses https; the built-in transport supports plain http:// static registries",
            manifest.display()
        ));
    }
    if registry.starts_with("http://") {
        let base = registry.trim_end_matches('/');
        if base.len() <= "http://".len() {
            return Err(format!(
                "{}: dependency registry '{registry}' is missing a host",
                manifest.display()
            ));
        }
        return Ok(RegistryLocation::Http(base.to_owned()));
    }
    if registry.contains("://") {
        return Err(format!(
            "{}: dependency registry '{registry}' has an unsupported scheme; use a directory or http://host:port",
            manifest.display()
        ));
    }
    Ok(RegistryLocation::Directory(registry_directory(manifest, registry)?))
}

/// One line of a static `<alias>.index`: the version, the SHA-256 of its
/// archive, and the archive file served relative to the index's base URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RegistryIndexEntry {
    pub(super) version: Version,
    pub(super) sha256: String,
    pub(super) file: String,
}

fn valid_registry_archive_file(file: &str) -> bool {
    !file.is_empty()
        && !file.starts_with('/')
        && !file.contains('\\')
        && !file.contains(':')
        && file.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
                })
        })
}

fn default_archive_file(alias: &str, version: Version) -> String {
    format!("{alias}-{version}.aepkg")
}

/// Parses a sparse index. Blank lines and `#` comments are ignored; a line is
/// `<version> <sha256> [archive-file]`, and a missing file defaults to
/// `<alias>-<version>.aepkg`. Entries are returned in version order.
pub(super) fn parse_registry_index(alias: &str, label: &str, source: &str) -> Result<Vec<RegistryIndexEntry>, String> {
    let mut entries: Vec<RegistryIndexEntry> = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let line_number = index + 1;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let version_text = parts.next().unwrap_or_default();
        let sha256 = parts.next().ok_or_else(|| format!(
            "{label}: line {line_number} of {alias}.index must be '<version> <sha256> [archive-file]'"
        ))?;
        let file = parts.next().map(str::to_owned);
        if parts.next().is_some() {
            return Err(format!(
                "{label}: line {line_number} of {alias}.index has extra fields; expected '<version> <sha256> [archive-file]'"
            ));
        }
        let version = Version::parse(version_text, false).ok_or_else(|| format!(
            "{label}: line {line_number} of {alias}.index has invalid version '{version_text}'"
        ))?;
        if !is_valid_sha256_hex(sha256) {
            return Err(format!(
                "{label}: line {line_number} of {alias}.index has invalid sha256 '{sha256}'"
            ));
        }
        let file = file.unwrap_or_else(|| default_archive_file(alias, version));
        if !valid_registry_archive_file(&file) {
            return Err(format!(
                "{label}: line {line_number} of {alias}.index has unsafe archive file '{file}'"
            ));
        }
        if entries.iter().any(|entry| entry.version == version) {
            return Err(format!(
                "{label}: {alias}.index has more than one entry for version {version}"
            ));
        }
        entries.push(RegistryIndexEntry { version, sha256: sha256.to_ascii_lowercase(), file });
    }
    entries.sort_by_key(|entry| entry.version);
    Ok(entries)
}

/// Where the archive for a selection comes from. A fresh static-index choice
/// downloads on demand; a lock pin or a local directory reads what is already
/// on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RegistryArchive {
    Local,
    Http { url: String, sha256: String },
}

/// The registry version MVS picked for a dependency alias, together with the
/// archive the emission walk will verify and extract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RegistrySelection {
    pub(super) version: Version,
    pub(super) archive_path: PathBuf,
    pub(super) archive: RegistryArchive,
}

/// Downloads a selected static-index archive into the cache and verifies its
/// SHA-256 before the bytes can be read or extracted. A verified cache hit is
/// reused without another request; offline mode refuses the request instead.
pub(super) fn materialize_registry_archive(alias: &str, selection: &RegistrySelection, offline: bool) -> Result<(), String> {
    let RegistryArchive::Http { url, sha256 } = &selection.archive else {
        return Ok(());
    };
    let expected = sha256.to_ascii_lowercase();
    if let Ok(bytes) = fs::read(&selection.archive_path)
        && ae_compiler::sha256::hex(&bytes) == expected
    {
        return Ok(());
    }
    if offline {
        return Err(format!("package '{alias}' archive {url}: {}", offline_registry_error(url)));
    }
    let bytes = http::get(url)
        .map_err(|error| format!("package '{alias}' archive {url}: {error}"))?;
    let observed = ae_compiler::sha256::hex(&bytes);
    if observed != expected {
        return Err(format!(
            "package '{alias}' archive {url} checksum mismatch: expected {expected}, observed {observed}"
        ));
    }
    let parent = selection.archive_path.parent().filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    let staging = crate::TempDir::create(parent)?;
    let staged = staging.0.join("archive.aepkg");
    fs::write(&staged, &bytes).map_err(|error| format!("{}: {error}", staged.display()))?;
    if selection.archive_path.is_file() {
        fs::remove_file(&selection.archive_path)
            .map_err(|error| format!("{}: {error}", selection.archive_path.display()))?;
    }
    fs::rename(&staged, &selection.archive_path)
        .map_err(|error| format!("{}: {error}", selection.archive_path.display()))
}

#[derive(Clone)]
struct RequirementRecord {
    requirement: Requirement,
    origin: PathBuf,
}

/// A logical node of the resolution walk. Path packages are keyed by their
/// canonical manifest path; registry packages by the canonical archive path so
/// that two aliases selecting the same archive are visited once per pass.
#[derive(Clone, PartialEq, Eq, Hash)]
enum RegistryNode {
    Path(PathBuf),
    Archive(PathBuf),
}

impl RegistryNode {
    fn display(&self) -> String {
        match self {
            RegistryNode::Path(path) | RegistryNode::Archive(path) => path.display().to_string(),
        }
    }
}

/// One pass of registry resolution. Each pass walks every reachable manifest,
/// collects every range that mentions a registry alias, and picks the minimum
/// version in the union of the registries that satisfies all of them (MVS).
/// A changed selection triggers another pass; selections only move to versions
/// that satisfy a larger constraint set, so the fixpoint terminates.
struct RegistryPass<'a> {
    lock_archives: &'a [ArchiveLockEntry],
    refresh_registry: bool,
    /// `ae test` includes the root package's `[dev-dependencies]` in the plan.
    include_dev: bool,
    /// `--offline`: no registry request may leave the process.
    offline: bool,
    lock_base: PathBuf,
    /// alias -> every requirement collected by this pass
    requirements: std::collections::HashMap<String, Vec<RequirementRecord>>,
    /// alias -> registry locations named by an edge in this pass
    registries: std::collections::HashMap<String, Vec<RegistryLocation>>,
    /// alias -> selection used while walking this pass (seeded from the previous pass)
    working: std::collections::HashMap<String, RegistrySelection>,
    visited: std::collections::HashSet<RegistryNode>,
    visiting: Vec<RegistryNode>,
}

impl<'a> RegistryPass<'a> {
    fn new(
        lock_archives: &'a [ArchiveLockEntry],
        refresh_registry: bool,
        include_dev: bool,
        offline: bool,
        lock_base: PathBuf,
        previous: &std::collections::HashMap<String, RegistrySelection>,
    ) -> Self {
        Self {
            lock_archives,
            refresh_registry,
            include_dev,
            offline,
            lock_base,
            requirements: std::collections::HashMap::new(),
            registries: std::collections::HashMap::new(),
            working: previous.clone(),
            visited: std::collections::HashSet::new(),
            visiting: Vec::new(),
        }
    }

    fn lock_entry(&self, alias: &str) -> Option<&'a ArchiveLockEntry> {
        self.lock_archives.iter().find(|entry| entry.name == alias)
    }

    fn locked(&self, alias: &str) -> Option<&'a ArchiveLockEntry> {
        if self.refresh_registry {
            return None;
        }
        self.lock_entry(alias)
    }

    fn locked_archive_path(&self, entry: &ArchiveLockEntry) -> PathBuf {
        match entry.archive_path.as_deref() {
            Some(raw) => resolve_recorded_path(&self.lock_base, raw),
            None => crate::cache::cache_root()
                .join("packages")
                .join(format!("{}-{}.aepkg", entry.name, entry.version)),
        }
    }

    fn enter(&mut self, node: &RegistryNode) -> Result<bool, String> {
        if let Some(start) = self.visiting.iter().position(|ancestor| ancestor == node) {
            let cycle = self.visiting[start..].iter().chain(std::iter::once(node))
                .map(RegistryNode::display).collect::<Vec<_>>().join(" -> ");
            return Err(format!("package dependency cycle: {cycle}"));
        }
        if self.visiting.len() == 128 {
            return Err(format!("{}: package dependency nesting exceeds 128 levels", node.display()));
        }
        if self.visited.contains(node) {
            return Ok(false);
        }
        self.visiting.push(node.clone());
        Ok(true)
    }

    fn walk_path(&mut self, manifest: &Path) -> Result<(), String> {
        let path = manifest.canonicalize().map_err(|error| format!("{}: {error}", manifest.display()))?;
        let node = RegistryNode::Path(path.clone());
        if !self.enter(&node)? {
            return Ok(());
        }
        let package = read_manifest(&path)?;
        let mut dependencies = package.dependencies;
        if self.visiting.len() == 1 && self.include_dev {
            merge_dev_dependencies(&mut dependencies, package.dev_dependencies);
        }
        let base = path.parent().map(Path::to_path_buf);
        let result = self.walk_dependencies(&path, base.as_deref(), &dependencies);
        self.visiting.pop();
        self.visited.insert(node);
        result
    }

    fn walk_archive(
        &mut self,
        alias: &str,
        selection: &RegistrySelection,
        expected_sha256: Option<&str>,
    ) -> Result<(), String> {
        // A fresh static-index choice is downloaded and checksum-verified
        // before resolution reads its manifest. Lock pins and local directory
        // archives already exist on disk and fail closed when absent.
        materialize_registry_archive(alias, selection, self.offline)?;
        // Read/verify before canonicalizing so a missing archive reports the
        // same package/checksum diagnostics as the emission walk.
        let bytes = match expected_sha256 {
            Some(expected) => verify_cached_archive(alias, &selection.archive_path, expected)?,
            None => fs::read(&selection.archive_path)
                .map_err(|error| format!("{}: {error}", selection.archive_path.display()))?,
        };
        let archive_path = selection.archive_path.canonicalize()
            .map_err(|error| format!("{}: {error}", selection.archive_path.display()))?;
        let node = RegistryNode::Archive(archive_path.clone());
        if !self.enter(&node)? {
            return Ok(());
        }
        let manifest = manifest_from_archive(alias, &archive_path, &bytes)?;
        let result = self.walk_dependencies(&archive_path, None, &manifest.dependencies);
        self.visiting.pop();
        self.visited.insert(node);
        result
    }

    fn walk_dependencies(
        &mut self,
        manifest: &Path,
        manifest_dir: Option<&Path>,
        dependencies: &toml::Table,
    ) -> Result<(), String> {
        for spec in dependency_specs(manifest, dependencies)? {
            if let Some(relative) = &spec.relative {
                let base = manifest_dir.ok_or_else(|| format!(
                    "{}: dependency '{}' path is not available inside a registry archive",
                    manifest.display(), spec.alias
                ))?;
                if relative.is_empty() {
                    return Err(format!(
                        "{}: dependency resolution for '{}' requires a nonempty path table",
                        manifest.display(), spec.alias
                    ));
                }
                let source = Path::new(relative);
                if source.has_root() || matches!(source.components().next(), Some(std::path::Component::Prefix(_))) {
                    return Err(format!(
                        "{}: dependency '{}' path must be relative to its manifest",
                        manifest.display(), spec.alias
                    ));
                }
                let dependency = base.join(source).join(MANIFEST);
                self.walk_path(&dependency)?;
                continue;
            }
            if let Some(registry) = &spec.registry {
                let requirement = spec.requirement.as_ref().expect("registry requires version");
                self.requirements.entry(spec.alias.clone()).or_default().push(RequirementRecord {
                    requirement: requirement.clone(),
                    origin: manifest.to_path_buf(),
                });
                // A locked registry dependency resolves from the pin alone; the
                // registry directory need not exist for an offline rebuild.
                if let Some(locked) = self.locked(&spec.alias) {
                    if !requirement.contains(locked.version) {
                        return Err(format!(
                            "{}: dependency '{}' requires version {requirement} but locked archive is {}",
                            manifest.display(), spec.alias, locked.version
                        ));
                    }
                    let selection = RegistrySelection {
                        version: locked.version,
                        archive_path: self.locked_archive_path(locked),
                        archive: RegistryArchive::Local,
                    };
                    self.working.insert(spec.alias.clone(), selection.clone());
                    self.walk_archive(&spec.alias, &selection, Some(locked.sha256.as_str()))?;
                    continue;
                }
                let location = registry_location(manifest, registry)?;
                if self.offline && let RegistryLocation::Http(base) = &location {
                    return Err(format!(
                        "{}: dependency '{}': {}",
                        manifest.display(), spec.alias, offline_registry_error(base)
                    ));
                }
                let locations = self.registries.entry(spec.alias.clone()).or_default();
                if !locations.contains(&location) {
                    locations.push(location.clone());
                }
                let selection = if let Some(selection) = self.working.get(&spec.alias) {
                    selection.clone()
                } else {
                    let candidates = scan_registry_candidates(&spec.alias, std::slice::from_ref(&location), self.offline)?;
                    candidates.into_iter().find(|candidate| requirement.contains(candidate.version))
                        .ok_or_else(|| format!(
                            "{}: dependency '{}' requires version {requirement} but no matching {} was found",
                            manifest.display(), spec.alias, location.missing_description(&spec.alias)
                        ))?
                };
                self.working.insert(spec.alias.clone(), selection.clone());
                self.walk_archive(&spec.alias, &selection, None)?;
                continue;
            }
            // An `archive`-only dependency (or a version-only cached one) is
            // pinned by its lock entry and does not participate in MVS.
            let locked = self.lock_entry(&spec.alias).ok_or_else(|| {
                format!(
                    "cached package '{}' has no locked archive entry in {}: expected <missing>, observed <not verified>",
                    spec.alias, self.lock_base.display()
                )
            })?;
            let selection = RegistrySelection {
                version: locked.version,
                archive_path: self.locked_archive_path(locked),
                archive: RegistryArchive::Local,
            };
            self.walk_archive(&spec.alias, &selection, Some(locked.sha256.as_str()))?;
        }
        Ok(())
    }

    /// Recomputes every registry selection from this pass's collected
    /// requirements. Returns the new map and whether it differs from the map
    /// the pass started with.
    fn recompute(
        &self,
        previous: &std::collections::HashMap<String, RegistrySelection>,
    ) -> Result<(std::collections::HashMap<String, RegistrySelection>, bool), String> {
        let mut next = std::collections::HashMap::new();
        for (alias, requirements) in &self.requirements {
            if let Some(locked) = self.locked(alias) {
                next.insert(alias.clone(), RegistrySelection {
                    version: locked.version,
                    archive_path: self.locked_archive_path(locked),
                    archive: RegistryArchive::Local,
                });
                continue;
            }
            let locations = self.registries.get(alias).cloned().unwrap_or_default();
            let candidates = scan_registry_candidates(alias, &locations, self.offline)?;
            let selected = candidates.iter().find(|candidate| {
                requirements.iter().all(|record| record.requirement.contains(candidate.version))
            });
            let Some(selection) = selected else {
                let required = requirements.iter()
                    .map(|record| format!("{} (from {})", record.requirement, record.origin.display()))
                    .collect::<Vec<_>>().join(", ");
                let considered = if candidates.is_empty() {
                    "<none>".to_owned()
                } else {
                    candidates.iter().map(|candidate| candidate.version.to_string()).collect::<Vec<_>>().join(", ")
                };
                return Err(format!(
                    "package '{alias}' has no version satisfying all requirements: {required}; candidate versions considered: {considered}"
                ));
            };
            next.insert(alias.clone(), selection.clone());
        }
        let changed = next != *previous;
        Ok((next, changed))
    }
}

/// Scans every registry directory that declared `alias` for
/// `<alias>-<version>.aepkg` files.
pub(super) fn scan_directory_candidates(alias: &str, registries: &[PathBuf]) -> Result<Vec<RegistrySelection>, String> {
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

fn registry_archive_url(base: &str, file: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), file)
}

/// Fetches `<base>/<alias>.index` and turns each line into a candidate whose
/// archive will be downloaded into the package cache on selection.
fn scan_http_candidates(alias: &str, base: &str) -> Result<Vec<RegistrySelection>, String> {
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
fn scan_registry_candidates(alias: &str, registries: &[RegistryLocation], offline: bool) -> Result<Vec<RegistrySelection>, String> {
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
fn manifest_from_archive(package: &str, archive_path: &Path, bytes: &[u8]) -> Result<Manifest, String> {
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
pub(super) fn resolve_registry_plan(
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
