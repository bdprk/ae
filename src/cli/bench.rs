use std::{env, ffi::OsString, path::{Path, PathBuf}, process::Command, time::Instant};

use ae_compiler::frontend;

use crate::{collect_ae_files, package};

use super::{build_c, TempDir};

/// `ae bench [source.ae|project]`: run every `benches/*.ae` program of a
/// package (or the named file) through the normal compile-and-execute path,
/// printing one `bench <path>: <millis> ms` line per program. A package with
/// no benches is not an error: the command reports it and exits 0.
pub(crate) fn bench_command(input: Option<&OsString>) -> Result<u8, String> {
    let input = match input {
        Some(input) => PathBuf::from(input),
        None => package::discover_manifest()?,
    };
    let benchmarks = match package::manifest_path(&input) {
        Some(manifest) => {
            let root = manifest.parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let directory = root.join("benches");
            let mut files = Vec::new();
            if directory.is_dir() {
                collect_ae_files(&directory, &mut files).map_err(|failure| failure.message)?;
                files.sort();
            }
            files
        }
        // A direct source file is its own benchmark.
        None => vec![input.clone()],
    };
    // Resolve the package the same way `check` does even when there is
    // nothing to run, so a broken manifest or lockfile is still reported.
    let entry = package::entry_path(&input)?;
    if benchmarks.is_empty() {
        println!("bench: no benches found");
        return Ok(0);
    }
    for benchmark in &benchmarks {
        let started = Instant::now();
        let c = frontend::compile_path_with_imports(benchmark, &entry.imports)?;
        let dir = TempDir::create(&env::temp_dir())?;
        let exe = build_c(&c, &dir.0, false, true, false, None)?;
        let status = Command::new(&exe).status()
            .map_err(|error| format!("cannot start benchmark {}: {error}", benchmark.display()))?;
        println!("bench {}: {} ms", benchmark.display(), started.elapsed().as_millis());
        if !status.success() {
            return Err(format!("benchmark {} exited with {status}", benchmark.display()));
        }
    }
    Ok(0)
}

pub(crate) fn locate_message(input: &Path, message: &str) -> String {
    let named = input.display().to_string();
    if message.contains(&format!("{named}:")) {
        return message.to_owned();
    }
    format!("{named}: {message}")
}
