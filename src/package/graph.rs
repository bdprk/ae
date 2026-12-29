use std::fs;
use std::path::{Path, PathBuf};

use super::lock::{lock_archive_path, parse_archive_entries, parse_lock_archives, verify_cached_archive, write_archive_entries_atomically, ArchiveLockEntry, PackageLock};
use super::manifest::{dependency_specs, merge_dev_dependencies, read_manifest, DependencySpec, Version, SUPPORTED_EDITIONS};
use super::registry::{materialize_registry_archive, resolve_registry_plan, RegistryArchive, RegistrySelection};
use super::{entry_path_inner, manifest_path, EntryOptions, PackageEntry, MANIFEST};

pub(crate) fn update_lock(manifest: &Path) -> Result<(), String> {
    let PackageEntry { path, imports, lock } = entry_path_inner(manifest, true, EntryOptions::default())?;
    let lock = match lock {
        Some(lock) => lock,
        None => {
            let canonical = manifest.canonicalize().map_err(|error| format!("{}: {error}", manifest.display()))?;
            let package = read_manifest(&canonical)?;
            PackageLock {
                path: manifest.with_file_name("ae.lock"),
                manifests: vec![(canonical, package.digest)],
                archive_lines: Vec::new(),
                extracted_roots: Vec::new(),
            }
        }
    };
    let tracked = ae_compiler::compile_path_pure_mir_tracked_with_imports(&path, &imports)?;
    let contents = lock.render(&tracked.units)?;
    let parent = lock.path.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let temporary = crate::TempDir::create(parent)?;
    let staged = temporary.0.join("ae.lock");
    fs::write(&staged, contents).map_err(|error| format!("{}: {error}", staged.display()))?;
    fs::rename(&staged, &lock.path).map_err(|error| format!("{}: {error}", lock.path.display()))
}

pub(crate) fn describe_graph(root: &Path) -> Result<String, String> {
    let mut graph = PathGraph {
        lock_path: Some(root.with_file_name("ae.lock")),
        ..PathGraph::default()
    };
    graph.visit(root)?;
    Ok(graph.output)
}

/// A package name already registered during the emission walk. `registry`
/// distinguishes a manifest extracted from a registry archive from a path
/// package, so the same name reached through both source kinds is a duplicate
/// identity even when the versions happen to match.
pub(super) struct PackageIdentity {
    pub(super) version: Version,
    pub(super) authority: std::collections::BTreeMap<String, bool>,
    pub(super) forbid_unsafe: bool,
    pub(super) manifest: PathBuf,
    registry: bool,
}

#[derive(Default)]
pub(super) struct PathGraph {
    pub(super) visiting: Vec<PathBuf>,
    pub(super) visited: std::collections::HashMap<PathBuf, Version>,
    pub(super) packages: std::collections::HashMap<String, PackageIdentity>,
    pub(super) output: String,
    pub(super) imports: ae_compiler::frontend::PackageImports,
    pub(super) manifests: Vec<(PathBuf, String)>,
    pub(super) lock_path: Option<PathBuf>,
    pub(super) lock_archives: Option<Vec<ArchiveLockEntry>>,
    pub(super) archive_lines: Vec<String>,
    pub(super) extracted_roots: Vec<PathBuf>,
    /// Multi-constraint MVS selection per registry dependency alias.
    pub(super) registry_plan: std::collections::HashMap<String, RegistrySelection>,
    /// `ae update` re-resolves `registry` dependencies instead of taking an
    /// existing lock entry as the answer.
    pub(super) refresh_registry: bool,
    /// `ae test` includes the root package's `[dev-dependencies]` in the graph.
    pub(super) include_dev: bool,
    /// `--offline`: no registry request may leave the process.
    pub(super) offline: bool,
}

impl PathGraph {
    pub(super) fn visit(&mut self, manifest: &Path) -> Result<Version, String> {
        self.registry_plan = resolve_registry_plan(
            manifest,
            self.lock_path.as_deref(),
            self.refresh_registry,
            self.include_dev,
            self.offline,
        )?;
        self.visit_inner(manifest, false)
    }

    fn resolve_archive_entry(&mut self, alias: &str) -> Result<ArchiveLockEntry, String> {
        let lock_path = self.lock_path.clone().ok_or_else(|| {
            format!("cached package '{alias}' requires ae.lock with a locked sha256 checksum (expected <missing>, observed <not verified>)")
        })?;
        if self.lock_archives.is_none() {
            let parsed = parse_lock_archives(&lock_path)?;
            self.lock_archives = Some(parsed);
        }
        let archives = self.lock_archives.as_ref().expect("populated");
        archives.iter().find(|entry| entry.name == alias).cloned().ok_or_else(|| {
            format!(
                "cached package '{alias}' has no locked archive entry in {}: expected <missing>, observed <not verified>",
                lock_path.display()
            )
        })
    }

    /// Like `resolve_archive_entry`, but a missing lockfile or entry is not an
    /// error: `registry` dependencies can resolve fresh from their directory on
    /// a first run. An entry that does exist pins the version and checksum.
    fn find_lock_archive(&mut self, alias: &str) -> Result<Option<ArchiveLockEntry>, String> {
        let Some(lock_path) = self.lock_path.clone() else { return Ok(None) };
        let exists = lock_path.try_exists().map_err(|error| format!("{}: {error}", lock_path.display()))?;
        if !exists {
            return Ok(None);
        }
        if self.lock_archives.is_none() {
            self.lock_archives = Some(parse_lock_archives(&lock_path)?);
        }
        Ok(self.lock_archives.as_ref().expect("populated")
            .iter().find(|entry| entry.name == alias).cloned())
    }

    fn visit_inner(&mut self, manifest: &Path, is_cached_archive: bool) -> Result<Version, String> {
        use std::fmt::Write;
        let path = manifest.canonicalize().map_err(|error| format!("{}: {error}", manifest.display()))?;
        if let Some(start) = self.visiting.iter().position(|ancestor| ancestor == &path) {
            let cycle = self.visiting[start..].iter().chain(std::iter::once(&path))
                .map(|member| member.display().to_string()).collect::<Vec<_>>().join(" -> ");
            return Err(format!("package dependency cycle: {cycle}"));
        }
        if let Some(version) = self.visited.get(&path) {
            return Ok(*version);
        }
        if self.visiting.len() == 128 {
            return Err(format!("{}: package dependency nesting exceeds 128 levels", manifest.display()));
        }

        let package = read_manifest(&path)?;
        let edition = ae_compiler::frontend::Edition::parse(&package.edition)
            .ok_or_else(|| format!("package.edition is not supported; this toolchain accepts: {}", SUPPORTED_EDITIONS.join(", ")))?;
        // Two copies of one package at different versions cannot both be
        // linked; name the two manifests instead of letting the second
        // silently shadow the first. A path package and a registry package
        // with the same name are distinct identities even at one version.
        if let Some(known) = self.packages.get(&package.name) {
            if known.registry != is_cached_archive {
                return Err(format!(
                    "{}: package '{}' has duplicate identity: {} package at {} and {} package at {}",
                    path.display(),
                    package.name,
                    if known.registry { "registry" } else { "path" },
                    known.manifest.display(),
                    if is_cached_archive { "registry" } else { "path" },
                    path.display()
                ));
            }
            if known.version != package.version {
                return Err(format!(
                    "{}: package '{}' is version {} here but version {} in {}",
                    path.display(), package.name, package.version, known.version, known.manifest.display()));
            }
        } else {
            self.packages.insert(package.name.clone(), PackageIdentity {
                version: package.version,
                manifest: path.clone(),
                authority: package.authority,
                forbid_unsafe: package.forbid_unsafe,
                registry: is_cached_archive,
            });
        }
        self.visiting.push(path.clone());
        let is_root = self.visiting.len() == 1;
        let mut edges = Vec::new();
        let mut imports = std::collections::BTreeMap::new();
        let mut dependencies = package.dependencies;
        if is_root && self.include_dev {
            merge_dev_dependencies(&mut dependencies, package.dev_dependencies);
        }
        for spec in dependency_specs(&path, &dependencies)? {
            let DependencySpec { alias, relative, archive_override, registry, requirement } = spec;
            if relative.is_none() && (requirement.is_some() || archive_override.is_some() || registry.is_some()) {
                let locked = match registry {
                    Some(_) => match if self.refresh_registry { None } else { self.find_lock_archive(&alias)? } {
                        Some(locked) => {
                            if let Some(requirement) = &requirement
                                && !requirement.contains(locked.version)
                            {
                                return Err(format!(
                                    "{}: dependency '{alias}' requires version {requirement} but locked archive is {}",
                                    path.display(), locked.version
                                ));
                            }
                            locked
                        }
                        None => {
                            let requirement = requirement.as_ref().expect("registry requires version");
                            let selection = self.registry_plan.get(&alias).cloned().ok_or_else(|| {
                                format!("{}: dependency '{alias}' has no registry resolution", path.display())
                            })?;
                            if !requirement.contains(selection.version) {
                                return Err(format!(
                                    "{}: dependency '{alias}' requires version {requirement} but resolved archive is {}",
                                    path.display(), selection.version
                                ));
                            }
                            materialize_registry_archive(&alias, &selection, self.offline)?;
                            let archive_path = selection.archive_path;
                            let bytes = fs::read(&archive_path)
                                .map_err(|error| format!("{}: {error}", archive_path.display()))?;
                            let sha256 = ae_compiler::sha256::hex(&bytes);
                            // A static HTTP archive is pinned by its checksum and
                            // name only; a machine-local cache path would make the
                            // lock unportable. Local directories keep their path.
                            let (archive_path, raw_line) = match &selection.archive {
                                RegistryArchive::Http { .. } => (
                                    None,
                                    format!("archive {alias} {} {sha256}", selection.version),
                                ),
                                RegistryArchive::Local => {
                                    let lock_base = self.lock_path.as_deref()
                                        .and_then(Path::parent)
                                        .filter(|p| !p.as_os_str().is_empty())
                                        .unwrap_or(Path::new("."));
                                    let recorded = lock_archive_path(lock_base, &archive_path);
                                    (Some(recorded.clone()), format!("archive {alias} {} {sha256} {recorded:?}", selection.version))
                                }
                            };
                            ArchiveLockEntry {
                                name: alias.clone(),
                                version: selection.version,
                                sha256,
                                archive_path,
                                raw_line,
                            }
                        }
                    },
                    None => self.resolve_archive_entry(&alias)?,
                };
                let lock_base = self.lock_path.as_deref()
                    .and_then(Path::parent)
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                let archive_path = match archive_override.as_deref().or(locked.archive_path.as_deref()) {
                    Some(raw) => resolve_recorded_path(lock_base, raw),
                    None => crate::cache::cache_root()
                        .join("packages")
                        .join(format!("{}-{}.aepkg", locked.name, locked.version)),
                };
                // Fail-closed SHA-256 verification BEFORE any extraction or compilation.
                let verified_bytes = verify_cached_archive(&alias, &archive_path, &locked.sha256)?;
                let extract_dir = crate::cache::cache_root()
                    .join("extracted")
                    .join(format!("{}-{}-{}", locked.name, locked.version, locked.sha256));
                if !extract_dir.join(MANIFEST).is_file() {
                    let entries = parse_archive_entries(&alias, &archive_path, &verified_bytes)?;
                    write_archive_entries_atomically(&extract_dir, &entries)?;
                }
                let canonical_extract = extract_dir.canonicalize()
                    .map_err(|error| format!("{}: {error}", extract_dir.display()))?;
                self.extracted_roots.push(canonical_extract.clone());
                self.archive_lines.push(locked.raw_line.clone());

                let extracted_manifest = canonical_extract.join(MANIFEST);
                self.visit_inner(&extracted_manifest, true)?;
                imports.insert(alias.clone(), canonical_extract.join("src").join("lib.ae"));
                edges.push((alias, format!("archive:{}", archive_path.display())));
                continue;
            }
            let relative = relative.filter(|value| !value.is_empty()).ok_or_else(|| {
                format!("{}: dependency resolution for '{alias}' requires a nonempty path table", path.display())
            })?;
            let source = Path::new(&relative);
            if source.has_root() || matches!(source.components().next(), Some(std::path::Component::Prefix(_))) {
                return Err(format!("{}: dependency '{alias}' path must be relative to its manifest", path.display()));
            }
            let dependency = path.parent()
                .ok_or_else(|| format!("{}: manifest path has no parent directory", path.display()))?
                .join(source).join(MANIFEST);
            let canonical = dependency.canonicalize().map_err(|error| format!("{}: {error}", dependency.display()))?;
            let version = self.visit_inner(&canonical, is_cached_archive)?;
            if let Some(requirement) = requirement
                && !requirement.contains(version)
            {
                return Err(format!("{}: dependency '{alias}' requires version {requirement} but {} is {version}",
                    path.display(), canonical.display()));
            }
            imports.insert(alias.clone(), canonical.with_file_name("src").join("lib.ae"));
            edges.push((alias, relative));
        }
        self.visiting.pop();
        if package.forbid_unsafe { self.imports.forbid_unsafe(path.with_file_name("src")); }
        self.imports.insert_package(path.with_file_name("src"), imports, edition);
        self.visited.insert(path.clone(), package.version);
        if !is_cached_archive {
            self.manifests.push((path.clone(), package.digest));
        }
        writeln!(self.output, "{} {} edition {} ({})", package.name, package.version, package.edition, path.display())
            .map_err(|error| format!("failed to format package graph: {error}"))?;
        for (alias, relative) in edges {
            writeln!(self.output, "  {alias} -> {relative}")
                .map_err(|error| format!("failed to format package graph: {error}"))?;
        }
        Ok(package.version)
    }
}

/// Resolves a recorded dependency path against the canonical package
/// directory. The base carries a Windows verbatim (`\\?\`) prefix after
/// canonicalization, and the OS refuses to fold `..` inside verbatim paths, so
/// `base.join(recorded).canonicalize()` would fail for `../name` entries; the
/// `..` components are folded lexically instead.
pub(super) fn resolve_recorded_path(base: &Path, recorded: &str) -> PathBuf {
    let recorded = Path::new(recorded);
    if recorded.is_absolute() {
        return recorded.to_path_buf();
    }
    let mut resolved = base.to_path_buf();
    for component in recorded.components() {
        match component {
            std::path::Component::ParentDir => { resolved.pop(); }
            std::path::Component::CurDir => {}
            _ => resolved.push(component.as_os_str()),
        }
    }
    resolved
}

/// Path from one canonical directory to another, using `/` separators so the
/// manifest reads the same on both platforms.
fn relative_directory(from: &Path, to: &Path) -> Result<String, String> {
    let from_parts: Vec<_> = from.components().collect();
    let to_parts: Vec<_> = to.components().collect();
    let shared = from_parts.iter().zip(&to_parts).take_while(|(a, b)| a == b).count();
    if shared == 0 {
        return Err(format!("cannot express {} relative to {}", to.display(), from.display()));
    }
    let mut parts = vec!["..".to_owned(); from_parts.len() - shared];
    for component in &to_parts[shared..] {
        let text = component.as_os_str().to_str()
            .ok_or_else(|| format!("cannot write a non-UTF-8 dependency path: {}", to.display()))?;
        parts.push(text.to_owned());
    }
    Ok(if parts.is_empty() { ".".to_owned() } else { parts.join("/") })
}

fn toml_string(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// Inserts one dependency line at the top of `[dependencies]`, creating the
/// section when the manifest has none. The rest of the file keeps its text.
fn insert_dependency_line(source: &str, line: &str) -> String {
    let mut out = String::new();
    let mut inserted = false;
    for existing in source.lines() {
        out.push_str(existing);
        out.push('\n');
        if !inserted && existing.trim() == "[dependencies]" {
            out.push_str(line);
            out.push('\n');
            inserted = true;
        }
    }
    if !inserted {
        if !out.ends_with('\n') { out.push('\n'); }
        out.push_str("\n[dependencies]\n");
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn dependency_key(line: &str) -> Option<&str> {
    let line = line.trim();
    if line.starts_with('#') || line.starts_with('[') { return None; }
    let (key, _) = line.split_once('=')?;
    Some(key.trim())
}

fn remove_dependency_line(source: &str, alias: &str) -> (String, bool) {
    let mut out = String::new();
    let mut in_dependencies = false;
    let mut removed = false;
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') { in_dependencies = trimmed == "[dependencies]"; }
        if in_dependencies && dependency_key(line) == Some(alias) {
            removed = true;
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, removed)
}

/// Adds a path dependency named after the target package. The manifest text is
/// edited in place (only the `[dependencies]` section grows) and the lockfile is
/// refreshed so an ordinary build keeps working.
pub(crate) fn add_dependency(input: &Path, target: &Path) -> Result<String, String> {
    let manifest = manifest_path(input)
        .ok_or_else(|| format!("{} is not a package directory or {MANIFEST}", input.display()))?
        .canonicalize().map_err(|error| format!("{}: {error}", input.display()))?;
    let root = manifest.parent()
        .ok_or_else(|| format!("{}: manifest path has no parent directory", manifest.display()))?;
    let target_manifest = if target.is_dir() { target.join(MANIFEST) } else { target.to_owned() };
    let target_manifest = target_manifest.canonicalize()
        .map_err(|error| format!("{}: {error}", target_manifest.display()))?;
    if target_manifest == manifest {
        return Err(format!("{}: a package cannot depend on itself", manifest.display()));
    }
    let package = read_manifest(&target_manifest)?;
    let alias = package.name.clone();
    let target_directory = target_manifest.parent()
        .ok_or_else(|| format!("{}: manifest path has no parent directory", target_manifest.display()))?;

    let source = fs::read_to_string(&manifest).map_err(|error| format!("{}: {error}", manifest.display()))?;
    let current = read_manifest(&manifest)?;
    if let Some(value) = current.dependencies.get(&alias) {
        let existing = value.as_table().and_then(|table| table.get("path")).and_then(toml::Value::as_str);
        let same = existing.map(|recorded| {
            resolve_recorded_path(root, recorded).canonicalize().ok() == Some(target_directory.to_owned())
        }).unwrap_or(false);
        if same {
            return Ok(format!("'{alias}' is already declared"));
        }
        return Err(format!("{MANIFEST}: dependency '{alias}' is already declared with a different source"));
    }
    let relative = relative_directory(root, target_directory)?;
    let line = format!("{alias} = {{ path = {} }}", toml_string(&relative));
    let updated = insert_dependency_line(&source, &line);
    fs::write(&manifest, updated).map_err(|error| format!("{}: {error}", manifest.display()))?;
    update_lock(&manifest)?;
    Ok(format!("added dependency '{alias}' at {relative}"))
}

/// Copy every local path dependency into `out/<alias>/` for an offline source
/// drop. The manifest is left untouched; callers can point a build at the
/// vendored directory explicitly. Existing destinations are refused rather
/// than overwritten (the user decides what to delete).
/// Removes a dependency by alias. The manifest edit is all-or-nothing; the
/// lockfile refresh is best-effort because the package's own sources may still
/// import the removed alias, and those imports have to be edited before the
/// package compiles and a fresh lock can be built. A failed refresh leaves the
/// old lock in place, so the next build reports it as stale instead of
/// silently trusting an outdated graph.
pub(crate) fn remove_dependency(input: &Path, alias: &str) -> Result<String, String> {
    let manifest = manifest_path(input)
        .ok_or_else(|| format!("{} is not a package directory or {MANIFEST}", input.display()))?
        .canonicalize().map_err(|error| format!("{}: {error}", input.display()))?;
    let source = fs::read_to_string(&manifest).map_err(|error| format!("{}: {error}", manifest.display()))?;
    let current = read_manifest(&manifest)?;
    if !current.dependencies.contains_key(alias) {
        return Err(format!("{}: no dependency named '{alias}'", manifest.display()));
    }
    let (updated, removed) = remove_dependency_line(&source, alias);
    if !removed {
        return Err(format!("{}: dependency '{alias}' is written in a form this command does not edit; remove it by hand",
            manifest.display()));
    }
    fs::write(&manifest, updated).map_err(|error| format!("{}: {error}", manifest.display()))?;
    match update_lock(&manifest) {
        Ok(()) => Ok(format!("removed dependency '{alias}'")),
        Err(error) => Ok(format!("removed dependency '{alias}'\n\
            ae.lock is now stale ({error});\n\
            run 'ae update' after removing imports of '{alias}'")),
    }
}
