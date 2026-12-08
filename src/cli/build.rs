use std::{env, fs, path::{Path, PathBuf}, process::Command, time::Instant};

use ae_compiler::sha256;

use crate::cache::{cache_entries, cache_limit, cache_manifest_matches, cache_root, cc_identity, dir_bytes, publish_cache, prune_cache, read_cache_total, touch_used, write_cache_total};

use super::timings_enabled;

/// Build the generated C. Results are cached under a key covering every
/// input that can change the executable: generated C text, optimization
/// mode, C compiler identity, compiler version, and target platform.
pub(crate) fn build_c(c: &str, dir: &Path, release: bool, use_cache: bool, shared: bool, artifact: Option<&str>) -> Result<PathBuf, String> {
    let exe_name = match (cfg!(windows), shared) {
        (true, false) => "program.exe",
        // A Windows DLL records its own file name in the import descriptor;
        // a host linked against it asks the loader for that exact name, so
        // the shared artifact must be built under the final output name.
        (true, true) => artifact.unwrap_or("program.dll"),
        (false, false) => "program",
        (false, true) => artifact.unwrap_or("libprogram.so"),
    };
    let cfile = dir.join("program.c");
    let exe = dir.join(exe_name);
    fs::write(&cfile, c).map_err(|e| format!("writing generated C: {e}"))?;
    let cc = env::var_os("AE_CC").unwrap_or_else(|| "gcc".into());
    // Release artifacts are what users ship: `-O3` pays off in the generated
    // scalar/container loops, and `-s` drops only the symbol table (debug
    // builds keep symbols and stay at -O0). Both flags participate in the
    // cache key through this string, so stale -O2 entries cannot answer.
    let optimization = if release { "-O3 -s" } else { "-O0" };

    let mut cache_entry: Option<PathBuf> = None;
    if use_cache {
        let cc_name = cc.to_string_lossy().into_owned();
        match cc_identity(&cc) {
            None => {
                // Without a toolchain identity the key cannot distinguish
                // compilers, so the safe answer is to compile every time.
                if timings_enabled() { eprintln!("ae cache: disabled (cannot identify the C compiler {cc_name:?})"); }
            }
            Some(identity) => {
                let key = sha256::hex_parts(&[
                    c.as_bytes(),
                    optimization.as_bytes(),
                    identity.as_bytes(),
                    cc_name.as_bytes(),
                    env!("CARGO_PKG_VERSION").as_bytes(),
                    if cfg!(windows) { &b"windows"[..] } else { &b"unix"[..] },
                    if shared { &b"shared"[..] } else { &b"executable"[..] },
                ]);
                let entry = cache_root().join("entries").join(key);
                let cached = entry.join(exe_name);
                if cached.is_file() && cache_manifest_matches(&entry, &cached) {
                    let started = Instant::now();
                    touch_used(&entry);
                    fs::copy(&cached, &exe).map_err(|e| format!("copying cached executable: {e}"))?;
                    // `fs::copy` carries the entry's permissions; an entry
                    // published before the executable bit was set would copy
                    // 0644, so heal the destination before running it.
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&exe, fs::Permissions::from_mode(0o755));
                    }
                    if timings_enabled() {
                        eprintln!("ae cache: hit");
                        eprintln!("ae timing: c_compile_and_link_ms={:.3} (cache hit)", started.elapsed().as_secs_f64() * 1000.0);
                    }
                    return Ok(exe);
                }
                // The key covers every input, so an entry that fails its
                // manifest is damaged, not a near-miss: drop it and rebuild.
                if entry.exists() { let _ = fs::remove_dir_all(&entry); }
                cache_entry = Some(entry);
            }
        }
    }

    let started = Instant::now();
    // Run the compiler *inside* the temporary directory with bare file names.
    // On Windows the MinGW toolchain converts the command line to the ANSI code
    // page, so an absolute path holding characters outside that code page (a
    // directory named 用户, for example) reaches the linker mangled and the
    // build dies with "cannot open output file". Relative names keep the
    // command line ASCII whatever the project or output path is.
    // Math builtins (ADR-60) call libm directly. MinGW serves those symbols
    // from the C runtime; glibc older than 2.35 needs an explicit -lm, so the
    // Linux link line carries it (a no-op stub where libm merged into libc).
    let mut command = Command::new(&cc);
    command.current_dir(dir).arg("-std=c11");
    for flag in optimization.split_ascii_whitespace() {
        command.arg(flag);
    }
    if shared {
        command.arg("-shared");
        if !cfg!(windows) { command.arg("-fPIC"); }
        // MinGW exports nothing from a DLL unless asked; a POSIX shared
        // object exports every non-static symbol by default.
        if cfg!(windows) { command.arg("-Wl,--export-all-symbols"); }
    }
    command.arg("program.c").arg("-o").arg(exe_name);
    if !cfg!(windows) { command.arg("-lm"); }
    let status = command.status().map_err(|e| format!("cannot start C compiler {:?}: {e}; set AE_CC to its executable", cc))?;
    if timings_enabled() {
        eprintln!("ae cache: miss");
        eprintln!("ae timing: c_compile_and_link_ms={:.3}", started.elapsed().as_secs_f64() * 1000.0);
    }
    if !status.success() { return Err(format!("C compiler failed: {status}")); }

    // Publishing is best effort: nothing here may turn a successful compile
    // into a failure, and a half-written entry must read as a miss.
    if let Some(entry) = cache_entry
        && publish_cache(&entry, &exe)
        && let Some(limit) = cache_limit()
    {
        // Deciding whether to prune must not cost a walk of both trees: the
        // running total answers it in one read, and only an over-limit total
        // (or a lost file) pays for the scan.
        let total = match read_cache_total() {
            Some(total) => {
                let total = total.saturating_add(dir_bytes(&entry));
                write_cache_total(total);
                total
            }
            None => {
                let (_, total) = cache_entries();
                write_cache_total(total);
                total
            }
        };
        if total > limit { prune_cache(limit); }
    }
    Ok(exe)
}
