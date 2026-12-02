use std::fs;
use std::path::{Path, PathBuf};

use super::manifest::{read_manifest, Version};
use super::registry::{parse_registry_index, RegistryIndexEntry};
use super::MANIFEST;

pub(crate) struct PackageLock {
    pub(super) path: PathBuf,
    pub(super) manifests: Vec<(PathBuf, String)>,
    pub(super) archive_lines: Vec<String>,
    pub(super) extracted_roots: Vec<PathBuf>,
}

/// Formats a source path relative to the lockfile's directory with `/`
/// separators. A non-UTF-8 component or a path on another filesystem root is
/// rejected, keeping the lock portable.
fn lock_relative_path(base: &Path, path: &Path) -> Result<String, String> {
    let from: Vec<_> = base.components().collect();
    let to: Vec<_> = path.components().collect();
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    if shared == 0 {
        return Err(format!("cannot lock a file on another filesystem root: {}", path.display()));
    }
    let mut parts = vec![".."; from.len() - shared];
    for component in &to[shared..] {
        parts.push(component.as_os_str().to_str().ok_or_else(|| format!(
            "cannot lock a non-UTF-8 path: {}", path.display()
        ))?);
    }
    Ok(parts.join("/"))
}

/// Records a registry archive path relative to the lockfile when the two
/// paths share a filesystem root, and as an absolute path otherwise; the
/// lock reader accepts both spellings.
pub(super) fn lock_archive_path(base: &Path, path: &Path) -> String {
    let from: Vec<_> = base.components().collect();
    let to: Vec<_> = path.components().collect();
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    if shared == 0 {
        return path.display().to_string();
    }
    let mut parts: Vec<String> = vec!["..".to_owned(); from.len() - shared];
    for component in &to[shared..] {
        match component.as_os_str().to_str() {
            Some(part) => parts.push(part.to_owned()),
            None => return path.display().to_string(),
        }
    }
    parts.join("/")
}

impl PackageLock {
    pub(super) fn render(&self, units: &[ae_compiler::frontend::SourceUnit]) -> Result<String, String> {
        use std::fmt::Write;
        let base = self.path.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let base = base.canonicalize().map_err(|error| format!("{}: {error}", base.display()))?;
        let local = |path: &Path| lock_relative_path(&base, path);

        let mut text = String::from("ae-lock-v1\n");
        let mut archives = self.archive_lines.clone();
        archives.sort();
        archives.dedup();
        for line in archives {
            writeln!(text, "{line}")
                .map_err(|error| format!("failed to format lockfile: {error}"))?;
        }
        for (path, digest) in &self.manifests {
            writeln!(text, "manifest {digest} {:?}", local(path)?)
                .map_err(|error| format!("failed to format lockfile: {error}"))?;
        }
        let mut sources = Vec::new();
        for unit in units {
            let path = unit.path.canonicalize().map_err(|error| format!("{}: {error}", unit.path.display()))?;
            if self.extracted_roots.iter().any(|root| path.starts_with(root)) {
                continue;
            }
            sources.push((local(&path)?, &unit.digest));
        }
        sources.sort();
        for (path, digest) in sources {
            writeln!(text, "source {digest} {path:?}")
                .map_err(|error| format!("failed to format lockfile: {error}"))?;
        }
        Ok(text)
    }

    pub fn verify(&self, units: &[ae_compiler::frontend::SourceUnit]) -> Result<(), String> {
        let recorded = fs::read_to_string(&self.path)
            .map_err(|error| format!("{}: {error}. Run ae update", self.path.display()))?;
        let actual = self.render(units)?;
        if recorded.lines().eq(actual.lines()) {
            return Ok(());
        }
        let mut locked_lines = recorded.lines();
        let mut actual_lines = actual.lines();
        let (expected, found) = loop {
            let locked = locked_lines.next();
            let observed = actual_lines.next();
            if locked != observed {
                break (locked.unwrap_or("<missing entry>"), observed.unwrap_or("<missing entry>"));
            }
        };
        Err(format!("{} is stale. Run ae update\n  locked: {expected}\n  actual: {found}", self.path.display()))
    }
}

const ARCHIVE_MAGIC: &[u8; 8] = b"AEAR1\0\0\0";

pub(super) fn is_valid_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Verifies a cached package archive's SHA-256 checksum against the expected
/// hex digest from `ae.lock` before any extraction or compilation begins.
/// Fails closed with an error naming the package, archive path, expected hash,
/// and observed hash.
pub(super) fn verify_cached_archive(
    package: &str,
    archive_path: &Path,
    expected_sha256: &str,
) -> Result<Vec<u8>, String> {
    if !is_valid_sha256_hex(expected_sha256) {
        let expected_display = if expected_sha256.is_empty() { "<missing>" } else { expected_sha256 };
        return Err(format!(
            "cached package '{package}' archive {} has missing or malformed checksum: expected {expected_display}, observed <not verified>",
            archive_path.display()
        ));
    }
    let expected = expected_sha256.to_ascii_lowercase();
    let bytes = fs::read(archive_path).map_err(|error| {
        format!(
            "cached package '{package}' archive missing or unreadable at {}: expected {expected}, observed <missing> ({error})",
            archive_path.display()
        )
    })?;
    let observed = ae_compiler::sha256::hex(&bytes);
    if observed != expected {
        return Err(format!(
            "cached package '{package}' archive checksum mismatch at {}: expected {expected}, observed {observed}",
            archive_path.display()
        ));
    }
    Ok(bytes)
}

fn validate_archive_entry_path(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() {
        return Err("archive contains an empty entry path".to_owned());
    }
    if raw.starts_with('/') || raw.starts_with('\\') || raw.contains('\\') {
        return Err(format!("archive entry path '{raw}' is unsafe"));
    }
    let mut normalized = PathBuf::new();
    for segment in raw.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(format!("archive entry path '{raw}' escapes extraction root"));
        }
        if segment.contains(':') {
            return Err(format!("archive entry path '{raw}' contains a drive prefix"));
        }
        normalized.push(segment);
    }
    Ok(normalized)
}

/// Packs `(relative_path, bytes)` entries into a deterministic `AEAR1` archive.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn pack_archive(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let mut sorted = Vec::with_capacity(entries.len());
    let mut seen = std::collections::HashSet::new();
    for &(path, data) in entries {
        validate_archive_entry_path(path)?;
        if !seen.insert(path) {
            return Err(format!("duplicate archive entry '{path}'"));
        }
        sorted.push((path, data));
    }
    sorted.sort_by_key(|(a, _)| *a);

    let count = u32::try_from(sorted.len()).map_err(|_| "archive has too many entries".to_owned())?;
    let mut out = Vec::new();
    out.extend_from_slice(ARCHIVE_MAGIC);
    out.extend_from_slice(&count.to_le_bytes());
    for (path, data) in sorted {
        let path_bytes = path.as_bytes();
        let path_len = u32::try_from(path_bytes.len())
            .map_err(|_| format!("archive entry path too long: '{path}'"))?;
        let data_len = u64::try_from(data.len())
            .map_err(|_| format!("archive entry too large: '{path}'"))?;
        out.extend_from_slice(&path_len.to_le_bytes());
        out.extend_from_slice(path_bytes);
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(data);
    }
    Ok(out)
}

pub(super) fn parse_archive_entries<'a>(package: &str, archive_path: &Path, bytes: &'a [u8]) -> Result<Vec<(PathBuf, &'a [u8])>, String> {
    if bytes.len() < ARCHIVE_MAGIC.len() + 4 || &bytes[..ARCHIVE_MAGIC.len()] != ARCHIVE_MAGIC {
        return Err(format!(
            "cached package '{package}' archive {} is invalid or truncated",
            archive_path.display()
        ));
    }
    let mut offset = ARCHIVE_MAGIC.len();
    let count = u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4 bytes")) as usize;
    offset += 4;

    let mut entries = Vec::with_capacity(count.min(1024));
    let mut seen = std::collections::HashSet::new();
    for _ in 0..count {
        if offset + 4 > bytes.len() {
            return Err(format!(
                "cached package '{package}' archive {} is truncated (missing entry path length)",
                archive_path.display()
            ));
        }
        let path_len = u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4 bytes")) as usize;
        offset += 4;
        if offset + path_len > bytes.len() {
            return Err(format!(
                "cached package '{package}' archive {} is truncated (missing entry path)",
                archive_path.display()
            ));
        }
        let raw_path = std::str::from_utf8(&bytes[offset..offset + path_len]).map_err(|_| {
            format!("cached package '{package}' archive {} contains non-UTF-8 entry path", archive_path.display())
        })?;
        offset += path_len;
        let rel_path = validate_archive_entry_path(raw_path)?;
        if !seen.insert(rel_path.clone()) {
            return Err(format!(
                "cached package '{package}' archive {} contains duplicate entry '{raw_path}'",
                archive_path.display()
            ));
        }
        if offset + 8 > bytes.len() {
            return Err(format!(
                "cached package '{package}' archive {} is truncated (missing entry size)",
                archive_path.display()
            ));
        }
        let data_len_u64 = u64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("8 bytes"));
        let data_len = usize::try_from(data_len_u64).map_err(|_| {
            format!("cached package '{package}' archive {} entry '{raw_path}' exceeds address space", archive_path.display())
        })?;
        offset += 8;
        if offset + data_len > bytes.len() {
            return Err(format!(
                "cached package '{package}' archive {} is truncated (missing entry contents for '{raw_path}')",
                archive_path.display()
            ));
        }
        let data = &bytes[offset..offset + data_len];
        offset += data_len;
        entries.push((rel_path, data));
    }
    if offset != bytes.len() {
        return Err(format!(
            "cached package '{package}' archive {} has unexpected trailing bytes",
            archive_path.display()
        ));
    }
    Ok(entries)
}

pub(super) fn write_archive_entries_atomically(dest_dir: &Path, entries: &[(PathBuf, &[u8])]) -> Result<(), String> {
    let parent = dest_dir.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    let staging = crate::TempDir::create(parent)?;
    for (rel_path, data) in entries {
        let target = staging.0.join(rel_path);
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        }
        fs::write(&target, data).map_err(|error| format!("{}: {error}", target.display()))?;
    }
    match fs::rename(&staging.0, dest_dir) {
        Ok(()) => Ok(()),
        Err(_) if dest_dir.is_dir() => Ok(()),
        Err(error) => Err(format!("{}: {error}", dest_dir.display())),
    }
}

/// Verifies `archive_path` against `expected_sha256` and extracts its contents
/// into `dest_dir` only after verification and entry path validation succeed.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn extract_verified_archive(
    package: &str,
    archive_path: &Path,
    expected_sha256: &str,
    dest_dir: &Path,
) -> Result<(), String> {
    let bytes = verify_cached_archive(package, archive_path, expected_sha256)?;
    let entries = parse_archive_entries(package, archive_path, &bytes)?;
    write_archive_entries_atomically(dest_dir, &entries)
}

/// Every `.ae` file under `directory`, recursively. Package publishing only
/// walks `src/`, so build outputs never enter the archive.
fn collect_source_files(directory: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("{}: {error}", directory.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", directory.display()))?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|error| format!("{}: {error}", path.display()))?;
        if file_type.is_dir() {
            collect_source_files(&path, out)?;
        } else if file_type.is_file() && path.extension().is_some_and(|extension| extension == "ae") {
            out.push(path);
        }
    }
    Ok(())
}

/// Publishes a package into a local filesystem registry. The archive carries
/// `ae.toml` plus every `.ae` file under `src/` in the deterministic `AEAR1`
/// format the cache verifies, and is written as
/// `<registry>/<name>-<version>.aepkg` from a staged temporary file.
pub(crate) fn publish_archive(manifest: &Path, registry: &Path) -> Result<String, String> {
    let manifest = manifest.canonicalize()
        .map_err(|error| format!("{}: {error}", manifest.display()))?;
    let package = read_manifest(&manifest)?;
    let root = manifest.parent()
        .ok_or_else(|| format!("{}: manifest path has no parent directory", manifest.display()))?;

    let mut entries: Vec<(String, Vec<u8>)> = vec![(
        MANIFEST.to_owned(),
        fs::read(&manifest).map_err(|error| format!("{}: {error}", manifest.display()))?,
    )];
    let mut sources = Vec::new();
    collect_source_files(&root.join("src"), &mut sources)?;
    sources.sort();
    for source in sources {
        let relative = source.strip_prefix(root)
            .map_err(|_| format!("{}: cannot publish a source outside the package root", source.display()))?;
        let mut name = String::new();
        for component in relative.components() {
            let part = component.as_os_str().to_str()
                .ok_or_else(|| format!("cannot publish non-UTF-8 path {}", source.display()))?;
            if !name.is_empty() { name.push('/'); }
            name.push_str(part);
        }
        let bytes = fs::read(&source).map_err(|error| format!("{}: {error}", source.display()))?;
        entries.push((name, bytes));
    }
    let borrowed: Vec<(&str, &[u8])> = entries.iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let archive = pack_archive(&borrowed)?;

    let destination = registry.join(format!("{}-{}.aepkg", package.name, package.version));
    // Round-trip the exact bytes before publishing: a truncated or malformed
    // archive must never reach the registry.
    let parsed = parse_archive_entries(&package.name, &destination, &archive)?;
    if parsed.len() != entries.len() {
        return Err(format!(
            "{}: archive contains {} entries but {} were packed",
            destination.display(), parsed.len(), entries.len()
        ));
    }

    fs::create_dir_all(registry).map_err(|error| format!("{}: {error}", registry.display()))?;
    let staging = crate::TempDir::create(registry)?;
    let staged = staging.0.join("archive.aepkg");
    fs::write(&staged, &archive).map_err(|error| format!("{}: {error}", staged.display()))?;
    // Windows cannot rename over an existing file, so a republish replaces
    // the old archive explicitly; the replacement bytes are already staged.
    if destination.is_file() {
        fs::remove_file(&destination).map_err(|error| format!("{}: {error}", destination.display()))?;
    }
    fs::rename(&staged, &destination).map_err(|error| format!("{}: {error}", destination.display()))?;

    // The sparse index is the HTTP transport's view of the same directory.
    // Republishing a version replaces its line; versions always render sorted.
    use std::fmt::Write as _;
    let index_path = registry.join(format!("{}.index", package.name));
    let mut index_entries = if index_path.is_file() {
        let source = fs::read_to_string(&index_path)
            .map_err(|error| format!("{}: {error}", index_path.display()))?;
        parse_registry_index(&package.name, &index_path.display().to_string(), &source)?
    } else {
        Vec::new()
    };
    let sha256 = ae_compiler::sha256::hex(&archive);
    let archive_file = format!("{}-{}.aepkg", package.name, package.version);
    index_entries.retain(|entry| entry.version != package.version);
    index_entries.push(RegistryIndexEntry { version: package.version, sha256, file: archive_file });
    index_entries.sort_by_key(|entry| entry.version);
    let mut index_text = String::new();
    for entry in &index_entries {
        writeln!(index_text, "{} {} {}", entry.version, entry.sha256, entry.file)
            .map_err(|error| format!("failed to format registry index: {error}"))?;
    }
    let staging = crate::TempDir::create(registry)?;
    let staged_index = staging.0.join("index");
    fs::write(&staged_index, &index_text).map_err(|error| format!("{}: {error}", staged_index.display()))?;
    if index_path.is_file() {
        fs::remove_file(&index_path).map_err(|error| format!("{}: {error}", index_path.display()))?;
    }
    fs::rename(&staged_index, &index_path).map_err(|error| format!("{}: {error}", index_path.display()))?;
    Ok(format!(
        "published {}-{} -> {} (index {})",
        package.name, package.version, destination.display(), index_path.display()
    ))
}

#[derive(Clone, Debug)]
pub(super) struct ArchiveLockEntry {
    pub(super) name: String,
    pub(super) version: Version,
    pub(super) sha256: String,
    pub(super) archive_path: Option<String>,
    pub(super) raw_line: String,
}

fn unquote_lock_path(token: &str) -> Option<String> {
    let inner = token.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next()? {
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                other => {
                    let _ = other;
                    return None;
                }
            }
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

pub(super) fn parse_lock_archives(lock_path: &Path) -> Result<Vec<ArchiveLockEntry>, String> {
    let text = fs::read_to_string(lock_path).map_err(|error| {
        format!("{}: cannot read lockfile ({error}); run ae update", lock_path.display())
    })?;
    let mut lines = text.lines();
    match lines.next() {
        Some("ae-lock-v1") => {}
        _ => return Err(format!("{}: invalid lockfile header (expected ae-lock-v1)", lock_path.display())),
    }
    let mut entries = Vec::new();
    for line in lines {
        let Some(rest) = line.strip_prefix("archive ") else { continue; };
        let mut parts = rest.splitn(4, ' ');
        let name = parts.next().unwrap_or("");
        let version_str = parts.next().unwrap_or("");
        let sha_str = parts.next().unwrap_or("");
        let path_part = parts.next().map(str::trim).filter(|s| !s.is_empty());
        if name.is_empty() || version_str.is_empty() {
            return Err(format!("{}: malformed archive lock entry '{line}'", lock_path.display()));
        }
        let archive_path = match path_part {
            Some(quoted) => Some(unquote_lock_path(quoted).ok_or_else(|| {
                format!("{}: malformed archive path in lock entry for '{name}'", lock_path.display())
            })?),
            None => None,
        };
        let display_archive = archive_path.as_deref().unwrap_or("<cache>");
        if !is_valid_sha256_hex(sha_str) {
            let expected_display = if sha_str.is_empty() { "<missing>" } else { sha_str };
            return Err(format!(
                "cached package '{name}' archive {display_archive} has missing or malformed checksum in {}: expected {expected_display}, observed <not verified>",
                lock_path.display()
            ));
        }
        let version = Version::parse(version_str, false).ok_or_else(|| {
            format!(
                "cached package '{name}' archive {display_archive} has invalid version '{version_str}' in {}",
                lock_path.display()
            )
        })?;
        entries.push(ArchiveLockEntry {
            name: name.to_owned(),
            version,
            sha256: sha_str.to_ascii_lowercase(),
            archive_path,
            raw_line: line.to_owned(),
        });
    }
    Ok(entries)
}

#[cfg(test)]
mod integrity_tests {
    use super::{extract_verified_archive, pack_archive, parse_lock_archives, verify_cached_archive};
    use std::fs;
    use std::path::PathBuf;

    fn unique_dir(label: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ae_pkg_integrity_{label}_{}_{id}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn valid_archive_verifies_and_extracts() {
        let dir = unique_dir("valid");
        let archive_path = dir.join("math-0.1.0.aepkg");
        let extract_dir = dir.join("extracted");
        let bytes = pack_archive(&[
            ("src/lib.ae", b"pub fn add(a: i64, b: i64) -> i64 { return a + b; }\n"),
            ("ae.toml", b"[package]\nname = \"math\"\nversion = \"0.1.0\"\nae = \"0.1\"\n"),
        ])
        .unwrap();
        let digest = ae_compiler::sha256::hex(&bytes);
        fs::write(&archive_path, &bytes).unwrap();

        extract_verified_archive("math", &archive_path, &digest, &extract_dir).unwrap();
        assert!(extract_dir.join("ae.toml").is_file());
        assert!(extract_dir.join("src/lib.ae").is_file());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tampered_one_byte_fails_closed_before_extraction() {
        let dir = unique_dir("tamper");
        let archive_path = dir.join("math-0.1.0.aepkg");
        let extract_dir = dir.join("extracted");
        let mut bytes = pack_archive(&[
            ("ae.toml", b"[package]\nname = \"math\"\nversion = \"0.1.0\"\nae = \"0.1\"\n"),
            ("src/lib.ae", b"pub fn v() -> i64 { return 1; }\n"),
        ])
        .unwrap();
        let expected = ae_compiler::sha256::hex(&bytes);
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        let observed = ae_compiler::sha256::hex(&bytes);
        fs::write(&archive_path, &bytes).unwrap();

        let err = extract_verified_archive("math", &archive_path, &expected, &extract_dir).unwrap_err();
        assert!(err.contains("math"), "{err}");
        assert!(err.contains("math-0.1.0.aepkg"), "{err}");
        assert!(err.contains(&expected), "{err}");
        assert!(err.contains(&observed), "{err}");
        assert!(!extract_dir.exists(), "extraction directory must not be created on checksum mismatch");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn truncated_missing_and_malformed_checksums_fail_closed() {
        let dir = unique_dir("edge");
        let missing_path = dir.join("missing.aepkg");
        let extract_dir = dir.join("extracted");
        let valid_hash = "0".repeat(64);

        let err_missing = verify_cached_archive("math", &missing_path, &valid_hash).unwrap_err();
        assert!(err_missing.contains("math") && err_missing.contains("missing.aepkg"), "{err_missing}");

        let err_malformed = verify_cached_archive("math", &missing_path, "not-a-sha256").unwrap_err();
        assert!(err_malformed.contains("math") && err_malformed.contains("not-a-sha256"), "{err_malformed}");

        let truncated_path = dir.join("truncated.aepkg");
        let mut bytes = pack_archive(&[("ae.toml", b"hello")]).unwrap();
        bytes.truncate(bytes.len() - 2);
        let trunc_hash = ae_compiler::sha256::hex(&bytes);
        fs::write(&truncated_path, &bytes).unwrap();
        let err_trunc = extract_verified_archive("math", &truncated_path, &trunc_hash, &extract_dir).unwrap_err();
        assert!(err_trunc.contains("truncated") && !extract_dir.exists(), "{err_trunc}");

        let lock_path = dir.join("ae.lock");
        fs::write(&lock_path, "ae-lock-v1\narchive math 0.1.0 badhash \"math-0.1.0.aepkg\"\n").unwrap();
        let err_lock = parse_lock_archives(&lock_path).unwrap_err();
        assert!(err_lock.contains("math") && err_lock.contains("badhash"), "{err_lock}");

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn path_traversal_and_absolute_paths_are_rejected() {
        assert!(pack_archive(&[("../evil.ae", b"x")]).is_err());
        assert!(pack_archive(&[("/etc/passwd", b"x")]).is_err());
        assert!(pack_archive(&[("C:\\evil.ae", b"x")]).is_err());
        assert!(pack_archive(&[("a\\b.ae", b"x")]).is_err());
    }
}
