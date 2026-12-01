use std::{env, ffi::{OsStr, OsString}, fs, path::{Path, PathBuf}, process::Command};

use ae_compiler::sha256;

use crate::USAGE;

pub(crate) fn cache_root() -> PathBuf {
    if let Some(dir) = env::var_os("AE_CACHE") { return PathBuf::from(dir); }
    if cfg!(windows) {
        if let Some(dir) = env::var_os("LOCALAPPDATA") { return PathBuf::from(dir).join("ae").join("cache"); }
    } else {
        if let Some(dir) = env::var_os("XDG_CACHE_HOME") { return PathBuf::from(dir).join("ae"); }
        if let Some(dir) = env::var_os("HOME") { return PathBuf::from(dir).join(".cache").join("ae"); }
    }
    env::temp_dir().join("ae-cache")
}

/// First line of the C compiler's --version output identifies the toolchain
/// inside cache keys. An unqueryable compiler yields None, and the caller then
/// disables the cache: reusing an entry we cannot attribute to a toolchain is
/// exactly the stale binary a cache must never serve.
pub(crate) fn cc_identity(cc: &OsStr) -> Option<String> {
    let out = Command::new(cc).arg("--version").output().ok()?;
    if !out.status.success() { return None; }
    let line = String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").trim().to_owned();
    if line.is_empty() { None } else { Some(line) }
}

/// A cache entry is usable only while its manifest still describes the bytes on
/// disk. Size plus content hash catches a truncated copy, a replaced file and
/// hand damage, which existence plus nonzero length did not.
pub(crate) fn cache_manifest_matches(entry: &Path, exe: &Path) -> bool {
    let Ok(manifest) = fs::read_to_string(entry.join("manifest")) else { return false };
    let Ok(bytes) = fs::read(exe) else { return false };
    manifest.trim_end() == format!("{} {}", bytes.len(), sha256::hex(&bytes))
}

/// Publishes an entry with the executable renamed into place before its
/// manifest: a crash between the two leaves a manifest that does not match,
/// which the next build reads as a miss rather than as a usable entry.
pub(crate) fn publish_cache(entry: &Path, exe: &Path) -> bool {
    let Ok(bytes) = fs::read(exe) else { return false };
    let Some(name) = exe.file_name().map(|n| n.to_string_lossy().into_owned()) else { return false };
    if fs::create_dir_all(entry).is_err() { return false; }
    let staging = entry.join(format!("{name}.{}.tmp", std::process::id()));
    if fs::write(&staging, &bytes).is_err() {
        let _ = fs::remove_file(&staging);
        return false;
    }
    // The entry is an executable: `fs::write` creates it 0644, and a cache
    // hit copies those permissions verbatim, so the bit is set before the
    // rename publishes it. Windows has no executable bit.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&staging, fs::Permissions::from_mode(0o755));
    }
    let manifest = entry.join(format!("manifest.{}.tmp", std::process::id()));
    if fs::write(&manifest, format!("{} {}", bytes.len(), sha256::hex(&bytes))).is_err() {
        let _ = fs::remove_file(&staging);
        return false;
    }
    if fs::rename(&staging, entry.join(&name)).is_err() {
        let _ = fs::remove_file(&staging);
        let _ = fs::remove_file(&manifest);
        return false;
    }
    let _ = fs::rename(&manifest, entry.join("manifest"));
    true
}

/// Cache size cap from AE_CACHE_LIMIT, in bytes. Zero or an unparseable
/// value means "no cap": a limit nobody asked for is worse than a growing
/// cache, and a typo must not silently delete entries.
pub(crate) fn cache_limit() -> Option<u64> {
    let raw = env::var_os("AE_CACHE_LIMIT")?;
    raw.to_str()?.trim().parse::<u64>().ok().filter(|n| *n > 0)
}

/// Sum of the regular files directly inside one cache entry directory. Both
/// layouts (executable plus manifest, generated C plus entry) are flat, so a
/// recursive walk would only add failure modes.
pub(crate) fn dir_bytes(dir: &Path) -> u64 {
    let Ok(read) = fs::read_dir(dir) else { return 0 };
    read.flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// Records a use so pruning can tell hot entries from cold ones. The marker
/// file's modification time is the clock; its contents would be a second
/// source of truth to keep in sync.
pub(crate) fn touch_used(entry: &Path) { let _ = fs::write(entry.join("used"), b""); }

/// Last use of an entry directory. The marker file exists only for executable
/// entries; for the frontend entries the directory's own timestamp is the
/// clock, which moves whenever an entry file is rewritten.
pub(crate) fn dir_used(dir: &Path) -> std::time::SystemTime {
    fs::metadata(dir.join("used")).and_then(|m| m.modified())
        .or_else(|_| fs::metadata(dir).and_then(|m| m.modified()))
        .unwrap_or(std::time::UNIX_EPOCH)
}

/// Drops least recently used entries until the cache fits the limit. Both the
/// executable cache and the frontend cache share the budget: a limit that
/// counted only one of them would not bound the disk this tool uses. Runs after
/// publishing; a delete that fails is not a build failure — the entry simply
/// survives to the next prune.
pub(crate) fn prune_cache(limit: u64) {
    let (mut found, mut total) = cache_entries();
    if total <= limit {
        write_cache_total(total);
        return;
    }
    found.sort_by_key(|(_, _, used)| *used);
    for (path, size, _) in found {
        if total <= limit { break; }
        if fs::remove_dir_all(&path).is_ok() { total = total.saturating_sub(size); }
    }
    write_cache_total(total);
}

/// Every entry directory of both trees with its size and last use, and the
/// bytes they hold together. Walking this is the expensive part of pruning
/// (two stats per entry, seconds on a cache with tens of thousands of
/// entries), so callers reach it only when the running total says the limit
/// may have been passed.
pub(crate) fn cache_entries() -> (Vec<(PathBuf, u64, std::time::SystemTime)>, u64) {
    let root = cache_root();
    let mut found: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    for sub in ["entries", "frontend"] {
        let Ok(read) = fs::read_dir(root.join(sub)) else { continue };
        for entry in read.flatten() {
            let path = entry.path();
            if !path.is_dir() { continue; }
            let (bytes, used) = (dir_bytes(&path), dir_used(&path));
            found.push((path, bytes, used));
        }
    }
    let total: u64 = found.iter().map(|(_, size, _)| size).sum();
    (found, total)
}

/// Running total of the two cache trees, kept beside them. It is advisory: a
/// stale or lost file costs one walk to rebuild and never changes what is
/// served, only when the next prune runs.
pub(crate) fn cache_total_path() -> PathBuf { cache_root().join("total") }

pub(crate) fn read_cache_total() -> Option<u64> {
    fs::read_to_string(cache_total_path()).ok()?.trim().parse::<u64>().ok()
}

pub(crate) fn write_cache_total(total: u64) {
    let _ = fs::write(cache_total_path(), total.to_string());
}

pub(crate) fn cache_command(subcommand: Option<&OsString>, file: Option<&OsString>) -> Result<u8, String> {
    let entries = cache_root().join("entries");
    let frontend_entries = cache_root().join("frontend");
    match subcommand.and_then(|s| s.to_str()) {
        None | Some("stats") => {
            let mut count = 0usize;
            let mut bytes = 0u64;
            if let Ok(read) = fs::read_dir(&entries) {
                for entry in read.flatten() {
                    if let Ok(meta) = fs::metadata(entry.path().join(if cfg!(windows) { "program.exe" } else { "program" })) {
                        count += 1;
                        bytes += meta.len();
                    }
                }
            }
            let mut frontend_count = 0usize;
            let mut frontend_bytes = 0u64;
            if let Ok(read) = fs::read_dir(&frontend_entries) {
                for entry in read.flatten() {
                    if let Ok(meta) = fs::metadata(entry.path().join("program.c")) {
                        frontend_count += 1;
                        frontend_bytes += meta.len();
                    }
                }
            }
            println!("entries: {count}");
            println!("bytes: {bytes}");
            println!("frontend entries: {frontend_count}");
            println!("frontend bytes: {frontend_bytes}");
            println!("limit: {}", cache_limit().map(|n| n.to_string()).unwrap_or_else(|| "none".into()));
            println!("dir: {}", entries.display());
            Ok(0)
        }
        Some("dir") => { println!("{}", entries.display()); Ok(0) }
        Some("clear") => {
            // Both caches are cleared together: leaving the frontend entries
            // behind would let a "cleared" cache still skip compilation.
            let mut cleared = false;
            for dir in [&entries, &frontend_entries] {
                match fs::remove_dir_all(dir) {
                    Ok(()) => { cleared = true; println!("cleared {}", dir.display()); }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(format!("clearing {}: {e}", dir.display())),
                }
            }
            // The running total describes the trees that just went away; a
            // fresh one restarts at zero instead of forcing an immediate
            // prune of the new cache.
            write_cache_total(0);
            if !cleared { println!("cache is already empty"); }
            Ok(0)
        }
        // The query engine's first consumer: run the incremental engine's
        // parse/interface/check queries over one source file and its direct
        // imports, then print the deterministic fingerprints and execution
        // counters (M5.3's dependency-recording and fingerprint rehearsal,
        // without changing what `build` caches).
        Some("query") => {
            let Some(file) = file else {
                return Err(format!("usage: ae cache query <file.ae>\n{USAGE}"));
            };
            let path = Path::new(file);
            let text = fs::read_to_string(path)
                .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
            let mut db = ae_query::QueryDb::new();
            let entry = ae_query::FileId(0);
            db.set_source(entry, path.display().to_string(), text);
            let first = db.parse_file(entry).map_err(|error| error.to_string())?;
            let base = path.parent().unwrap_or_else(|| Path::new("."));
            for (index, import) in first.imports.iter().enumerate() {
                let resolved = base.join(import);
                let Ok(imported_text) = fs::read_to_string(&resolved) else { continue };
                let imported = ae_query::FileId((index + 1) as u32);
                db.set_source(imported, resolved.display().to_string(), imported_text);
                db.register_import(entry, imported);
            }
            let parsed = db.parse_file(entry).map_err(|error| error.to_string())?;
            let checked = db.check_file(entry).map_err(|error| error.to_string())?;
            let interface = db.public_interface_fingerprint(entry).map_err(|error| error.to_string())?;
            // M5.3.02: per-function edges to imported public declarations.
            let function_edges = db.function_dependencies(entry).map_err(|error| error.to_string())?;
            let stats = db.stats();
            println!("file: {}", parsed.path);
            println!("declarations: {}", parsed.declarations.len());
            println!("imports: {}", parsed.imports.len());
            println!("parse diagnostics: {}", parsed.diagnostics.len());
            println!("parse fingerprint: {:016x}", parsed.fingerprint.0);
            println!("interface fingerprint: {:016x}", interface.0);
            println!("check fingerprint: {:016x}", checked.fingerprint.0);
            println!("imported interfaces: {}", checked.imported_interfaces.len());
            println!("function edges: {}", function_edges.edges.len());
            for (function, imported) in &function_edges.edges {
                let ids: Vec<String> = imported.iter().map(|id| id.0.to_string()).collect();
                println!("  {function} -> [{}]", ids.join(", "));
            }
            println!("dependencies: {}", db.dependencies_of(entry).len());
            println!("parse executions: {}", stats.parse_executions);
            println!("interface executions: {}", stats.interface_executions);
            println!("check executions: {}", stats.check_executions);
            Ok(0)
        }
        Some(other) => Err(format!("unknown cache subcommand '{other}'; expected dir, clear, stats, or query <file>\n{USAGE}")),
    }
}
