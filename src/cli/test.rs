use std::{path::Path, time::Instant};

use ae_compiler::{frontend, harness, sha256};

use super::{
    run_source, timings_enabled, ArtifactKind, Backend, Profile, RunRequest,
};

pub(crate) fn run_tests(
    input: &Path,
    filter: Option<&str>,
    use_interp: bool,
    _backend: Backend,
    imports: &frontend::PackageImports,
) -> Result<u8, String> {
    let started = Instant::now();
    // The staged copy is dropped (and deleted) on every path below.
    let program = harness::prepare(input, filter)?;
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
    let import_key = sha256::hex(format!("{imports:?}").as_bytes());
    let code = run_source(RunRequest {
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
    })?;
    if timings_enabled() {
        eprintln!(
            "ae timing: test_ms={:.3} tests={}",
            started.elapsed().as_secs_f64() * 1000.0,
            program.tests.len()
        );
    }
    Ok(code)
}
