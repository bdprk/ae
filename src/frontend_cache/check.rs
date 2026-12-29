//! Successful plain checks share the frontend cache's eviction and clear policy.
//! Store only digests and interface fingerprints. Diagnostics are never cached.
use super::{Path, canonical_root, entry_dir, frontend, fs, sha256, tool_identity};
use crate::cache;

fn decode(text: &str, identity: &str) -> Option<Vec<(String, u64)>> {
    let (checksum, payload) = text.split_once('\n')?;
    if sha256::hex(payload.as_bytes()) != checksum {
        return None;
    }
    let mut lines = payload.lines();
    if lines.next()? != identity {
        return None;
    }
    lines
        .map(|line| {
            let (key, fp) = line.split_once(' ')?;
            if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) || fp.len() != 16 {
                return None;
            }
            Some((key.to_owned(), u64::from_str_radix(fp, 16).ok()?))
        })
        .collect()
}

fn publish(dir: &Path, identity: &str, modules: &[(String, u64)]) -> std::io::Result<()> {
    use std::fmt::Write;
    let mut payload = format!("{identity}\n");
    for (key, fp) in modules {
        writeln!(payload, "{key} {fp:016x}").unwrap();
    }
    let checksum = sha256::hex(payload.as_bytes());
    fs::create_dir_all(dir)?;
    let staging = dir.join(format!("check.{}.tmp", std::process::id()));
    let result = fs::write(&staging, format!("{checksum}\n{payload}"))
        .and_then(|()| fs::rename(&staging, dir.join("check")));
    if result.is_err() {
        let _ = fs::remove_file(staging);
    }
    result
}

pub(crate) fn check(
    input: &Path,
    imports: &frontend::PackageImports,
    import_key: &str,
    timings: bool,
) -> Result<(), String> {
    let trace = [
        "AE_QUERY_VERIFY",
        "AE_DEBUG_CFG",
        "AE_DROP_DEBUG",
        "AE_ROUTE_REPORT",
        "AE_ROUTE_REASONS",
        "AE_DEBUG_MIR",
        "AE_PHASE_SPLIT",
    ];
    if trace.iter().any(|name| std::env::var_os(name).is_some()) {
        return frontend::check_path_with_imports(input, imports);
    }
    let Some(root) = canonical_root(input) else {
        return frontend::check_path_with_imports(input, imports);
    };
    let dir = entry_dir(&cache::cache_root(), "check", &root);
    let identity = tool_identity("check-v1", import_key);
    let previous = fs::read_to_string(dir.join("check"))
        .ok()
        .and_then(|text| decode(&text, &identity))
        .unwrap_or_default();
    let result = frontend::check_incremental(input, imports, &previous)?;
    if timings {
        let status = if result.hit { "hit" } else { "miss" };
        let interfaces = if previous.is_empty() || result.modules.is_empty() {
            "unavailable"
        } else if previous.iter().map(|row| row.1).eq(result.modules.iter().map(|row| row.1)) {
            "stable"
        } else {
            "changed"
        };
        eprintln!(
            "ae check-cache: {status} interfaces_reused={} interfaces={interfaces}",
            result.reused_interfaces
        );
    }
    if result.hit {
        cache::touch_used(&dir);
    } else if !result.modules.is_empty()
        && publish(&dir, &identity, &result.modules).is_ok()
        && let Some(limit) = cache::cache_limit()
    {
        cache::prune_cache(limit);
    }
    Ok(())
}
