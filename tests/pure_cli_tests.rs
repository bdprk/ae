use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ae-pure-cli-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn ae_test_pure_runs_sample_test_file() {
    let dir = temp_dir("test-pure");
    let cache = dir.join("cache");
    let source = dir.join("sample_test.ae");
    fs::write(
        &source,
        "fn add(a: i64, b: i64) -> i64 { return a + b; }\n\
         fn test_add_passes() -> i64 {\n\
             if add(20, 22) == 42 { return 0; }\n\
             return 1;\n\
         }\n",
    )
    .unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .arg("test")
        .arg(&source)
        .arg("--pure")
        .output()
        .unwrap();

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    assert!(
        stderr.contains("ae backend: pure MIR -> C11"),
        "expected pure backend marker in stderr, got: {stderr}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ae_test_rejects_conflicting_pure_and_interp() {
    let dir = temp_dir("test-conflict");
    let source = dir.join("sample_test.ae");
    fs::write(&source, "fn test_ok() -> i64 { return 0; }\n").unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_ae"))
        .arg("test")
        .arg(&source)
        .arg("--pure")
        .arg("--interp")
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("--pure") && stderr.contains("--interp"),
        "expected usage error mentioning --pure and --interp, got: {stderr}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ae_build_pure_repeat_hits_frontend_cache() {
    let dir = temp_dir("build-cache");
    let cache = dir.join("cache");
    let source = dir.join("main.ae");
    fs::write(&source, "fn main() { print(42); }\n").unwrap();

    let out1 = dir.join(if cfg!(windows) { "app1.exe" } else { "app1" });
    let out2 = dir.join(if cfg!(windows) { "app2.exe" } else { "app2" });

    let first = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&out1)
        .arg("--pure")
        .output()
        .unwrap();
    let first_err = String::from_utf8_lossy(&first.stderr);
    assert!(first.status.success(), "first build failed: {first_err}");
    assert!(
        first_err.contains("ae frontend-cache: miss"),
        "expected cache miss on first build, got: {first_err}"
    );

    let second = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&out2)
        .arg("--pure")
        .output()
        .unwrap();
    let second_err = String::from_utf8_lossy(&second.stderr);
    assert!(second.status.success(), "second build failed: {second_err}");
    assert!(
        second_err.contains("ae frontend-cache: hit"),
        "expected cache hit on repeat build, got: {second_err}"
    );

    let run = Command::new(&out2).output().unwrap();
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ae_backend_env_selects_pure_and_legacy_overrides_it() {
    let dir = temp_dir("env-toggle");
    let cache = dir.join("cache");
    let main_src = dir.join("main.ae");
    let test_src = dir.join("suite_test.ae");
    fs::write(&main_src, "fn main() { print(7); }\n").unwrap();
    fs::write(&test_src, "fn test_seven() -> i64 { return 0; }\n").unwrap();

    // `AE_BACKEND=pure` selects the pure backend for `build`, `run`, and `test`.
    let exe_pure = dir.join(if cfg!(windows) { "p.exe" } else { "p" });
    let build_pure = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .env("AE_BACKEND", "pure")
        .arg("build")
        .arg(&main_src)
        .arg("-o")
        .arg(&exe_pure)
        .output()
        .unwrap();
    let build_pure_err = String::from_utf8_lossy(&build_pure.stderr);
    assert!(build_pure.status.success(), "{build_pure_err}");
    assert!(
        build_pure_err.contains("ae backend: pure MIR -> C11"),
        "expected pure backend for AE_BACKEND=pure build, got: {build_pure_err}"
    );

    let test_pure = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .env("AE_BACKEND", "pure")
        .arg("test")
        .arg(&test_src)
        .output()
        .unwrap();
    let test_pure_err = String::from_utf8_lossy(&test_pure.stderr);
    assert!(test_pure.status.success(), "{test_pure_err}");
    assert!(
        test_pure_err.contains("ae backend: pure MIR -> C11"),
        "expected pure backend for AE_BACKEND=pure test, got: {test_pure_err}"
    );

    // `--legacy` overrides `AE_BACKEND=pure`.
    let exe_legacy = dir.join(if cfg!(windows) { "l.exe" } else { "l" });
    let build_legacy = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .env("AE_BACKEND", "pure")
        .arg("build")
        .arg(&main_src)
        .arg("-o")
        .arg(&exe_legacy)
        .arg("--legacy")
        .output()
        .unwrap();
    let build_legacy_err = String::from_utf8_lossy(&build_legacy.stderr);
    assert!(build_legacy.status.success(), "{build_legacy_err}");
    assert!(
        !build_legacy_err.contains("ae backend: pure MIR -> C11"),
        "--legacy should override AE_BACKEND=pure on build, got: {build_legacy_err}"
    );

    let test_legacy = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .env("AE_BACKEND", "pure")
        .arg("test")
        .arg(&test_src)
        .arg("--legacy")
        .output()
        .unwrap();
    let test_legacy_err = String::from_utf8_lossy(&test_legacy.stderr);
    assert!(test_legacy.status.success(), "{test_legacy_err}");
    assert!(
        !test_legacy_err.contains("ae backend: pure MIR -> C11"),
        "--legacy should override AE_BACKEND=pure on test, got: {test_legacy_err}"
    );

    let run_legacy = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .env("AE_BACKEND", "pure")
        .arg("run")
        .arg(&main_src)
        .arg("--legacy")
        .output()
        .unwrap();
    let run_legacy_err = String::from_utf8_lossy(&run_legacy.stderr);
    assert!(run_legacy.status.success(), "{run_legacy_err}");
    assert!(
        !run_legacy_err.contains("ae backend: pure MIR -> C11"),
        "--legacy should override AE_BACKEND=pure on run, got: {run_legacy_err}"
    );
    assert_eq!(String::from_utf8_lossy(&run_legacy.stdout).trim(), "7");

    let _ = fs::remove_dir_all(&dir);
}
