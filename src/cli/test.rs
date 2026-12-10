use std::{env, path::Path, process::Command, time::Instant};

use ae_compiler::{frontend, harness, sha256};

use super::{
    build_c, run_source, timings_enabled, ArtifactKind, Backend, Profile, RunRequest, TempDir,
};

pub(crate) fn run_tests(
    input: &Path,
    filter: Option<&str>,
    use_interp: bool,
    backend: Backend,
    imports: &frontend::PackageImports,
) -> Result<u8, String> {
    let started = Instant::now();
    // The staged copy is dropped (and deleted) on every path below.
    let program = match harness::prepare(input, filter) {
        Ok(program) => program,
        // A suite with no tests is a green zero-test run (like `cargo test`
        // with an empty file); a typo'd filter still errors inside prepare.
        Err(err) if err.contains("no test functions found") => {
            println!("{err}");
            return Ok(0);
        }
        Err(err) => return Err(err),
    };
    if use_interp {
        match frontend::interpret_path_with_imports(&program.staging, imports) {
            Ok((out, code)) => {
                print!("{out}");
                if timings_enabled() {
                    eprintln!(
                        "ae timing: test_interp_ms={:.3} tests={}",
                        started.elapsed().as_secs_f64() * 1000.0,
                        program.tests.len()
                    );
                }
                return Ok(code);
            }
            Err((out, msg)) => {
                print!("{out}");
                return Err(msg);
            }
        }
    }
    let code = if backend == Backend::Pure {
        let import_key = sha256::hex(format!("{imports:?}").as_bytes());
        run_source(RunRequest {
            cmd: "run",
            input: &program.staging,
            output: None,
            program_args: &[],
            profile: Profile::Debug,
            backend: Backend::Pure,
            artifact: ArtifactKind::Executable,
            import_key: &import_key,
            imports,
            lock: None,
        })?
    } else {
        let c = frontend::compile_path_with_imports(&program.staging, imports)?;
        let dir = TempDir::create(&env::temp_dir())?;
        let exe = build_c(&c, &dir.0, false, true, false, None)?;
        let status = Command::new(&exe)
            .status()
            .map_err(|e| format!("cannot start test program: {e}"))?;
        status.code().and_then(|n| u8::try_from(n).ok()).unwrap_or(1)
    };
    if timings_enabled() {
        eprintln!(
            "ae timing: test_ms={:.3} tests={}",
            started.elapsed().as_secs_f64() * 1000.0,
            program.tests.len()
        );
    }
    Ok(code)
}
