use std::{env, path::Path, process::Command, time::Instant};

use ae_compiler::{frontend, harness};

use super::{build_c, timings_enabled, TempDir};

pub(crate) fn run_tests(input: &Path, filter: Option<&str>, use_interp: bool, imports: &frontend::PackageImports) -> Result<u8, String> {
    let started = Instant::now();
    // The staged copy is dropped (and deleted) on every path below.
    let program = harness::prepare(input, filter)?;
    if use_interp {
        match frontend::interpret_path_with_imports(&program.staging, imports) {
            Ok((out, code)) => {
                print!("{out}");
                if timings_enabled() {
                    eprintln!("ae timing: test_interp_ms={:.3} tests={}", started.elapsed().as_secs_f64() * 1000.0, program.tests.len());
                }
                return Ok(code);
            }
            Err((out, msg)) => {
                print!("{out}");
                return Err(msg);
            }
        }
    }
    let c = frontend::compile_path_with_imports(&program.staging, imports)?;
    let dir = TempDir::create(&env::temp_dir())?;
    let exe = build_c(&c, &dir.0, false, true, false, None)?;
    let status = Command::new(&exe).status().map_err(|e| format!("cannot start test program: {e}"))?;
    if timings_enabled() {
        eprintln!("ae timing: test_ms={:.3} tests={}", started.elapsed().as_secs_f64() * 1000.0, program.tests.len());
    }
    Ok(status.code().and_then(|n| u8::try_from(n).ok()).unwrap_or(1))
}
