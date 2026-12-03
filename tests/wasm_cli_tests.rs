use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ae-wasm-cli-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

const SCALAR_LOOP_AE: &str = "\
fn sum_to(n: i64) -> i64 {
    var acc: i64 = 0;
    var i: i64 = 1;
    while i <= n {
        acc = acc + i;
        i = i + 1;
    }
    return acc;
}

fn main() {
    let result: i64 = sum_to(10);
    if result == 55 {
        return;
    }
}
";

#[test]
fn ae_emit_wat_produces_valid_module_for_scalar_loop_program() {
    let dir = temp_dir("emit-wat");
    let source = dir.join("loop_sum.ae");
    fs::write(&source, SCALAR_LOOP_AE).unwrap();

    let first = Command::new(env!("CARGO_BIN_EXE_ae"))
        .arg("emit-wat")
        .arg(&source)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&first.stderr);
    assert!(first.status.success(), "emit-wat failed: {stderr}");
    let wat = String::from_utf8(first.stdout).unwrap();
    assert!(
        wat.starts_with("(module\n") && wat.trim_end().ends_with(')'),
        "expected `(module ...)` WAT output, got:\n{wat}"
    );
    assert!(
        wat.contains("(func $main") && wat.contains("(export \"main\""),
        "expected lowered main function and export in WAT, got:\n{wat}"
    );
    assert!(
        wat.contains("loop") && wat.contains("i64.add"),
        "expected loop and scalar i64.add in WAT, got:\n{wat}"
    );

    let second = Command::new(env!("CARGO_BIN_EXE_ae"))
        .arg("emit-wat")
        .arg(&source)
        .output()
        .unwrap();
    assert!(second.status.success());
    assert_eq!(
        wat,
        String::from_utf8(second.stdout).unwrap(),
        "emit-wat output must be deterministic"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ae_build_target_wasm32_writes_wasm_binary_without_c_compiler() {
    let dir = temp_dir("build-wasm32");
    let source = dir.join("loop_sum.ae");
    let out_wasm = dir.join("out.wasm");
    fs::write(&source, SCALAR_LOOP_AE).unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CC", "nonexistent_cc_binary")
        .arg("build")
        .arg(&source)
        .arg("--target=wasm32")
        .arg("-o")
        .arg(&out_wasm)
        .output()
        .unwrap();

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "ae build --target=wasm32 failed: {stderr}"
    );
    let bytes = fs::read(&out_wasm).unwrap();
    assert!(
        bytes.starts_with(b"\0asm\x01\0\0\0"),
        "expected WebAssembly 1.0 magic+version header, got: {:?}",
        &bytes[..bytes.len().min(8)]
    );

    // Also accept space-separated `--target wasm32` and verify no-overwrite `create_new` rule.
    let out_space = dir.join("out_space.wasm");
    let space = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CC", "nonexistent_cc_binary")
        .arg("build")
        .arg(&source)
        .arg("--target")
        .arg("wasm32")
        .arg("-o")
        .arg(&out_space)
        .output()
        .unwrap();
    assert!(
        space.status.success(),
        "ae build --target wasm32 failed: {}",
        String::from_utf8_lossy(&space.stderr)
    );
    assert_eq!(fs::read(&out_space).unwrap(), bytes);

    // Existing output file must not be overwritten.
    fs::write(&out_wasm, b"keep-me").unwrap();
    let overwrite = Command::new(env!("CARGO_BIN_EXE_ae"))
        .arg("build")
        .arg(&source)
        .arg("--target=wasm32")
        .arg("-o")
        .arg(&out_wasm)
        .output()
        .unwrap();
    assert_eq!(overwrite.status.code(), Some(1));
    assert_eq!(fs::read(&out_wasm).unwrap(), b"keep-me");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ae_build_rejects_unknown_and_conflicting_targets_with_exit_2() {
    let dir = temp_dir("target-errors");
    let source = dir.join("main.ae");
    let out_wasm = dir.join("out.wasm");
    fs::write(&source, "fn main() -> i64 { return 0; }\n").unwrap();

    let unknown = Command::new(env!("CARGO_BIN_EXE_ae"))
        .arg("build")
        .arg(&source)
        .arg("--target=foo")
        .arg("-o")
        .arg(&out_wasm)
        .output()
        .unwrap();
    assert_eq!(unknown.status.code(), Some(2));
    let unknown_err = String::from_utf8_lossy(&unknown.stderr);
    assert!(
        unknown_err.contains("foo") && unknown_err.contains("wasm32"),
        "expected clear unsupported target error, got: {unknown_err}"
    );

    let legacy_conflict = Command::new(env!("CARGO_BIN_EXE_ae"))
        .arg("build")
        .arg(&source)
        .arg("--target=wasm32")
        .arg("--legacy")
        .arg("-o")
        .arg(&out_wasm)
        .output()
        .unwrap();
    assert_eq!(legacy_conflict.status.code(), Some(2));
    let legacy_err = String::from_utf8_lossy(&legacy_conflict.stderr);
    assert!(
        legacy_err.contains("--target=wasm32") && legacy_err.contains("--legacy"),
        "expected --legacy conflict error, got: {legacy_err}"
    );

    let shared_conflict = Command::new(env!("CARGO_BIN_EXE_ae"))
        .arg("build")
        .arg(&source)
        .arg("--target=wasm32")
        .arg("--shared")
        .arg("-o")
        .arg(&out_wasm)
        .output()
        .unwrap();
    assert_eq!(shared_conflict.status.code(), Some(2));
    let shared_err = String::from_utf8_lossy(&shared_conflict.stderr);
    assert!(
        shared_err.contains("--target=wasm32") && shared_err.contains("--shared"),
        "expected --shared conflict error, got: {shared_err}"
    );

    let _ = fs::remove_dir_all(&dir);
}
