mod editions;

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
fn ae_new_scaffolds_a_testable_package() {
    let dir = temp_dir("new-scaffold");
    let cache = dir.join("cache");
    let pkg = dir.join("hello");

    let new = Command::new(env!("CARGO_BIN_EXE_ae"))
        .arg("new")
        .arg(&pkg)
        .output()
        .unwrap();
    assert!(new.status.success(), "{}", String::from_utf8_lossy(&new.stderr));
    assert!(pkg.join("ae.toml").is_file());
    assert!(pkg.join("src/main.ae").is_file());
    assert!(pkg.join("src/test.ae").is_file());

    let test = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .current_dir(&pkg)
        .arg("test")
        .output()
        .unwrap();
    assert!(test.status.success(), "{}", String::from_utf8_lossy(&test.stderr));
    assert!(String::from_utf8_lossy(&test.stdout).contains("PASS test_hello"));

    // A single non-path argument is a test-name filter, not an input path.
    let filtered = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .current_dir(&pkg)
        .arg("test")
        .arg("test_hello")
        .output()
        .unwrap();
    assert!(filtered.status.success(), "{}", String::from_utf8_lossy(&filtered.stderr));
    assert!(String::from_utf8_lossy(&filtered.stdout).contains("ok: 1 passed"));

    // The documented quickstart works end to end on the scaffolded package.
    let run = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .current_dir(&pkg)
        .arg("run")
        .output()
        .unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert!(String::from_utf8_lossy(&run.stdout).contains("Hello, ae!"));
    let exe = pkg.join(if cfg!(windows) { "hello.exe" } else { "hello" });
    let build = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .current_dir(&pkg)
        .arg("build")
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let artifact = Command::new(&exe).output().unwrap();
    assert!(artifact.status.success());
    assert!(String::from_utf8_lossy(&artifact.stdout).contains("Hello, ae!"));
    for args in [&["fmt", "--check", "."][..], &["vet"][..]] {
        let out = Command::new(env!("CARGO_BIN_EXE_ae"))
            .env("AE_CACHE", &cache)
            .current_dir(&pkg)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // A broken suite must fail vet, not only ae test.
    fs::write(
        pkg.join("src/test.ae"),
        "fn test_bad() -> i64 {\n    return missing();\n}\n",
    )
    .unwrap();
    let bad_vet = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .current_dir(&pkg)
        .arg("vet")
        .output()
        .unwrap();
    assert!(!bad_vet.status.success(), "broken test suite passed vet");
    assert!(
        String::from_utf8_lossy(&bad_vet.stderr).contains("unknown function 'missing'"),
        "{}",
        String::from_utf8_lossy(&bad_vet.stderr)
    );

    // Deleting the suite leaves a usable project: no test files is not an error.
    fs::remove_file(pkg.join("src/test.ae")).unwrap();
    let none = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .current_dir(&pkg)
        .arg("test")
        .output()
        .unwrap();
    assert!(none.status.success(), "{}", String::from_utf8_lossy(&none.stderr));
    assert!(String::from_utf8_lossy(&none.stdout).contains("no test files"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ae_std_import_resolves_from_an_external_project() {
    let dir = temp_dir("std-import");
    let cache = dir.join("cache");
    let pkg = dir.join("app");
    let std_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("std");
    let new = Command::new(env!("CARGO_BIN_EXE_ae"))
        .arg("new")
        .arg(&pkg)
        .output()
        .unwrap();
    assert!(new.status.success(), "{}", String::from_utf8_lossy(&new.stderr));
    fs::write(
        pkg.join("src/main.ae"),
        "use \"std/core/string_utils.ae\";\nfn main() { print(pad_left(\"7\", 3, \"0\")); }\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_STD", &std_root)
        .current_dir(&pkg)
        .arg("run")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("007"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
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
fn ae_backend_defaults_to_pure_and_rejects_legacy() {
    let dir = temp_dir("env-toggle");
    let cache = dir.join("cache");
    let main_src = dir.join("main.ae");
    let test_src = dir.join("suite_test.ae");
    fs::write(&main_src, "fn main() { print(7); }\n").unwrap();
    fs::write(&test_src, "fn test_seven() -> i64 { return 0; }\n").unwrap();

    // Default (no flag, no `AE_BACKEND`) selects the pure backend for `build`, `run`, and `test`.
    let exe_default = dir.join(if cfg!(windows) { "d.exe" } else { "d" });
    let build_default = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .env_remove("AE_BACKEND")
        .arg("build")
        .arg(&main_src)
        .arg("-o")
        .arg(&exe_default)
        .output()
        .unwrap();
    let build_default_err = String::from_utf8_lossy(&build_default.stderr);
    assert!(build_default.status.success(), "{build_default_err}");
    assert!(
        build_default_err.contains("ae backend: pure MIR -> C11"),
        "expected pure backend by default on build, got: {build_default_err}"
    );

    let run_default = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", dir.join("cache-run-default"))
        .env("AE_TIMINGS", "1")
        .env_remove("AE_BACKEND")
        .arg("run")
        .arg(&main_src)
        .output()
        .unwrap();
    let run_default_err = String::from_utf8_lossy(&run_default.stderr);
    assert!(run_default.status.success(), "{run_default_err}");
    assert!(
        run_default_err.contains("ae backend: pure MIR -> C11"),
        "expected pure backend by default on run, got: {run_default_err}"
    );
    assert_eq!(String::from_utf8_lossy(&run_default.stdout).trim(), "7");

    let test_default = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .env_remove("AE_BACKEND")
        .arg("test")
        .arg(&test_src)
        .output()
        .unwrap();
    let test_default_err = String::from_utf8_lossy(&test_default.stderr);
    assert!(test_default.status.success(), "{test_default_err}");
    assert!(
        test_default_err.contains("ae backend: pure MIR -> C11"),
        "expected pure backend by default on test, got: {test_default_err}"
    );

    let exe_env_legacy = dir.join(if cfg!(windows) { "el.exe" } else { "el" });
    let build_env_legacy = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_BACKEND", "legacy")
        .arg("build")
        .arg(&main_src)
        .arg("-o")
        .arg(&exe_env_legacy)
        .output()
        .unwrap();
    let build_env_legacy_err = String::from_utf8_lossy(&build_env_legacy.stderr);
    assert_eq!(build_env_legacy.status.code(), Some(2), "{build_env_legacy_err}");
    assert!(
        build_env_legacy_err.contains("legacy backend has been removed"),
        "expected AE_BACKEND=legacy rejection on build, got: {build_env_legacy_err}"
    );

    let run_legacy = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .arg("run")
        .arg(&main_src)
        .arg("--legacy")
        .output()
        .unwrap();
    let run_legacy_err = String::from_utf8_lossy(&run_legacy.stderr);
    assert_eq!(run_legacy.status.code(), Some(2), "{run_legacy_err}");
    assert!(
        run_legacy_err.contains("legacy backend has been removed"),
        "expected --legacy rejection on run, got: {run_legacy_err}"
    );

    let test_legacy = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .arg("test")
        .arg(&test_src)
        .arg("--legacy")
        .output()
        .unwrap();
    let test_legacy_err = String::from_utf8_lossy(&test_legacy.stderr);
    assert_eq!(test_legacy.status.code(), Some(2), "{test_legacy_err}");
    assert!(
        test_legacy_err.contains("legacy backend has been removed"),
        "expected --legacy rejection on test, got: {test_legacy_err}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ae_build_shared_pure_omits_main_wrapper_and_caches_separately() {
    let dir = temp_dir("shared-pure");
    let cache = dir.join("cache");
    let source = dir.join("lib.ae");
    fs::write(
        &source,
        "#[no_mangle]\npub extern \"C\" fn pure_add(a: i64, b: i64) -> i64 { return a + b; }\nfn main() { print(pure_add(1, 2)); }\n",
    )
    .unwrap();

    // First build as executable with `--pure`: misses `"pure"` cache.
    let exe_out = dir.join(if cfg!(windows) { "prog.exe" } else { "prog" });
    let exe_build = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&exe_out)
        .arg("--pure")
        .output()
        .unwrap();
    let exe_err = String::from_utf8_lossy(&exe_build.stderr);
    assert!(exe_build.status.success(), "exe build failed: {exe_err}");
    assert!(
        exe_err.contains("ae frontend-cache: miss"),
        "expected cache miss on initial exe build, got: {exe_err}"
    );

    // Building the same source with `--shared --pure` must NOT hit the `"pure"` executable cache.
    let artifact_name = if cfg!(windows) { "libpure1.dll" } else { "libpure1.so" };
    let shared1 = dir.join(artifact_name);
    let shared_first = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .arg("build")
        .arg("--shared")
        .arg("--pure")
        .arg(&source)
        .arg("-o")
        .arg(&shared1)
        .output()
        .unwrap();
    let shared_first_err = String::from_utf8_lossy(&shared_first.stderr);
    assert!(shared_first.status.success(), "shared build failed: {shared_first_err}");
    assert!(
        shared_first_err.contains("ae frontend-cache: miss"),
        "expected cache miss on initial --shared --pure build, got: {shared_first_err}"
    );
    assert!(shared1.is_file(), "shared artifact missing: {}", shared1.display());

    // Repeat `ae build --shared --pure` hits the `"pure-shared"` cache.
    let artifact2_name = if cfg!(windows) { "libpure2.dll" } else { "libpure2.so" };
    let shared2 = dir.join(artifact2_name);
    let shared_second = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CACHE", &cache)
        .env("AE_TIMINGS", "1")
        .arg("build")
        .arg("--shared")
        .arg("--pure")
        .arg(&source)
        .arg("-o")
        .arg(&shared2)
        .output()
        .unwrap();
    let shared_second_err = String::from_utf8_lossy(&shared_second.stderr);
    assert!(shared_second.status.success(), "repeat shared build failed: {shared_second_err}");
    assert!(
        shared_second_err.contains("ae frontend-cache: hit"),
        "expected cache hit on repeat --shared --pure build, got: {shared_second_err}"
    );

    // Link a C host with its own `main()` against the shared library to prove no duplicate `main()`.
    let host_c = dir.join("host.c");
    fs::write(
        &host_c,
        "#include <stdint.h>\n#include <stdio.h>\nextern int64_t pure_add(int64_t a, int64_t b);\nint main(void) { printf(\"%lld\\n\", (long long)pure_add(20, 22)); return 0; }\n",
    )
    .unwrap();
    let cc = std::env::var_os("AE_CC").unwrap_or_else(|| "gcc".into());
    let host_exe = dir.join(if cfg!(windows) { "host.exe" } else { "host" });
    let mut compile = Command::new(&cc);
    compile.current_dir(&dir).arg("-std=c11").arg("host.c").arg(artifact2_name);
    if !cfg!(windows) {
        compile.arg("-Wl,-rpath,$ORIGIN");
    }
    compile.arg("-o").arg(&host_exe);
    let compiled = compile.output().unwrap();
    assert!(
        compiled.status.success(),
        "host compile failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let run = Command::new(&host_exe).output().unwrap();
    assert!(run.status.success(), "host run failed: {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ae_spec_prints_single_page_reference() {
    let out = Command::new(env!("CARGO_BIN_EXE_ae"))
        .arg("spec")
        .output()
        .unwrap();
    assert!(out.status.success(), "ae spec failed: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("# AE Language Specification"));
    assert!(stdout.contains("Edition 2027"));
}

#[test]
fn edition_2026_frozen_corpus_runs_unmodified() {
    for (name, src, expected_path) in editions::edition_2026() {
        let expected = fs::read_to_string(expected_path).unwrap().replace("\r\n", "\n");
        for extra in [&[][..], &["--interp"][..]] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_ae"));
            cmd.arg("run").arg(&src).args(extra);
            let out = cmd.output().unwrap();
            assert!(
                out.status.success(),
                "edition 2026 corpus '{name}' failed ({extra:?}): {}",
                String::from_utf8_lossy(&out.stderr)
            );
            // Normalize CRLF: expected files use LF, the compiler emits CRLF on Windows.
            let stdout = String::from_utf8(out.stdout).expect("valid UTF-8 stdout");
            assert_eq!(
                stdout.replace("\r\n", "\n"),
                expected,
                "edition 2026 corpus '{name}' stdout drift ({extra:?})"
            );
        }
    }
}

#[test]
fn official_packages_check_clean() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for pkg in ["ae-formats", "ae-http", "ae-tui", "ae-mcp", "ae-agent"] {
        let root = manifest_dir.join("packages").join(pkg);
        for (command, dir) in [("test", root.clone()), ("run", root.join("tests"))] {
            let out = Command::new(env!("CARGO_BIN_EXE_ae"))
                .current_dir(dir)
                .env("AE_STD", manifest_dir.join("std"))
                .arg(command)
                .output()
                .unwrap();
            let stdout = String::from_utf8(out.stdout).unwrap();
            assert!(
                out.status.success(),
                "{pkg} {command} failed: {stdout}{}",
                String::from_utf8_lossy(&out.stderr)
            );
            if command == "test" {
                assert!(stdout.contains("PASS test_"), "{pkg}: {stdout}");
            } else {
                assert_eq!(stdout.trim(), format!("{pkg} ok"));
            }
        }
    }
}

#[test]
fn ae_fix_edition_2027_is_idempotent() {
    let dir = temp_dir("fix-e2027");
    let src_dir = dir.join("src");
    fs::create_dir_all(&src_dir).unwrap();
    let manifest = dir.join("ae.toml");
    let main_ae = src_dir.join("main.ae");
    fs::write(
        &manifest,
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2026\"\nae = \"1.0.2\"\nentry = \"src/main.ae\"\n",
    )
    .unwrap();
    fs::write(
        &main_ae,
        "use \"std/std/fs.ae\";\nuse \"std/core/clone.ae\";\nfn main() { let v: vec[i64] = vec[42]; print(v[0]); }\n",
    )
    .unwrap();

    let first = Command::new(env!("CARGO_BIN_EXE_ae"))
        .args(["fix", "--edition", "2027"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));

    let after_first_src = fs::read_to_string(&main_ae).unwrap();
    let after_first_toml = fs::read_to_string(&manifest).unwrap();
    assert!(after_first_src.contains("use std::os::fs;"), "{after_first_src}");
    assert!(after_first_src.contains("use std::core::clone;"), "{after_first_src}");
    assert!(after_first_src.contains("Vec[i64]"), "{after_first_src}");
    assert!(after_first_toml.contains("edition = \"2027\""), "{after_first_toml}");

    let migrated = Command::new(env!("CARGO_BIN_EXE_ae"))
        .current_dir(&dir)
        .env("AE_STD", PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("std"))
        .arg("run")
        .output()
        .unwrap();
    assert!(migrated.status.success(), "{}", String::from_utf8_lossy(&migrated.stderr));
    assert_eq!(String::from_utf8_lossy(&migrated.stdout).trim(), "42");

    // Second run must be a byte-identical no-op.
    let second = Command::new(env!("CARGO_BIN_EXE_ae"))
        .args(["fix", "--edition", "2027"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(second.status.success(), "{}", String::from_utf8_lossy(&second.stderr));
    assert_eq!(fs::read_to_string(&main_ae).unwrap(), after_first_src);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), after_first_toml);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn failed_migration_does_not_change_the_manifest_or_earlier_sources() {
    let dir = temp_dir("migration-preflight");
    let src = dir.join("src");
    fs::create_dir_all(&src).unwrap();
    let manifest = "[package]\nname = 'demo'\nversion = '0.1.0'\nedition = '2026'\nae = '1.0.2'\n";
    let original = "use \"std/std/fs.ae\";\nfn main() {}\n";
    fs::write(dir.join("ae.toml"), manifest).unwrap();
    fs::write(src.join("main.ae"), original).unwrap();
    fs::write(src.join("z.ae"), "fn broken() { print(\"unterminated); }").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_ae"))
        .args(["fix", "--edition", "2027"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("z.ae"));
    assert_eq!(fs::read_to_string(dir.join("ae.toml")).unwrap(), manifest);
    assert_eq!(fs::read_to_string(src.join("main.ae")).unwrap(), original);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn edition_2027_imports_obey_the_owning_package_and_ignore_vec_in_paths() {
    let dir = temp_dir("edition-imports");
    fs::create_dir_all(dir.join("src")).unwrap();
    let manifest = "[package]\nname = 'demo'\nversion = '0.1.0'\nedition = '2026'\nae = '1.0.2'\n";
    let entry = dir.join("src/main.ae");
    fs::write(dir.join("ae.toml"), manifest).unwrap();
    fs::write(&entry, "use std::os::vec;\nfn main() { print(42); }").unwrap();
    let run = || Command::new(env!("CARGO_BIN_EXE_ae"))
        .current_dir(&dir)
        .env("AE_STD", PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("std"))
        .arg("run")
        .output()
        .unwrap();
    let old = run();
    assert!(!old.status.success());
    assert!(String::from_utf8_lossy(&old.stderr).contains("expected a string path"));
    fs::write(dir.join("ae.toml"), manifest.replace("2026", "2027")).unwrap();
    let new = run();
    assert!(new.status.success(), "{}", String::from_utf8_lossy(&new.stderr));
    assert_eq!(String::from_utf8_lossy(&new.stdout).trim(), "42");
    fs::write(&entry, "fn main() { let a = vec[1]; print(a[0]); }").unwrap();
    let invalid = run();
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("ae fix --edition 2027"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn spec_examples_compile_and_run_in_the_documented_edition() {
    let out = Command::new(env!("CARGO_BIN_EXE_ae")).arg("spec").output().unwrap();
    assert!(out.status.success());
    assert!((4096..=6144).contains(&out.stdout.len()), "{} bytes", out.stdout.len());
    let page = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
    let mut cases = 0;
    let mut edition = "2026";
    let mut lines = page.lines();
    while let Some(line) = lines.next() {
        if line.starts_with("## ") && line.contains("Edition 2027") {
            edition = "2027";
        }
        if line != "```ae" { continue; }
        cases += 1;
        let source = lines.by_ref().take_while(|s| *s != "```").collect::<Vec<_>>().join("\n");
        assert_eq!(lines.next(), Some("```text"), "missing output for example {cases}");
        let expected = lines.by_ref().take_while(|s| *s != "```").collect::<Vec<_>>().join("\n") + "\n";
        let dir = temp_dir("spec");
        fs::create_dir(dir.join("src")).unwrap();
        fs::write(dir.join("ae.toml"), format!("[package]\nname = 'demo'\nversion = '0.1.0'\nedition = '{edition}'\nae = '1.0.2'\n")).unwrap();
        fs::write(dir.join("src/main.ae"), &source).unwrap();
        for interp in [false, true] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_ae"));
            cmd.current_dir(&dir).env("AE_STD", PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("std")).arg("run");
            if interp { cmd.arg("--interp"); }
            let output = cmd.output().unwrap();
            assert!(output.status.success(), "example {cases}, interp={interp}: {}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(String::from_utf8(output.stdout).unwrap().replace("\r\n","\n"), expected, "example {cases}, interp={interp}");
        }
        fs::remove_dir_all(dir).unwrap();
    }
    assert!(cases >= 4);
    assert_eq!(cases, page.matches("```ae").count());
}
