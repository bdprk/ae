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
    let summary = ae_codegen_wasm::validate_wasm_binary(&bytes)
        .expect("wasm32 scalar loop binary must pass structural validation");
    assert_eq!(summary.func_count, 2);
    assert!(!summary.has_memory);
    assert_eq!(summary.export_names, vec!["fn#0", "main"]);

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
        unknown_err.contains("foo")
            && unknown_err.contains("wasm32")
            && unknown_err.contains("wasm32-wasi"),
        "expected clear unsupported target error, got: {unknown_err}"
    );

    for (target_flag, target_val) in [("wasm32", "wasm32"), ("wasm32-wasi", "wasm32-wasi")] {
        let legacy_conflict = Command::new(env!("CARGO_BIN_EXE_ae"))
            .arg("build")
            .arg(&source)
            .arg(format!("--target={target_val}"))
            .arg("--legacy")
            .arg("-o")
            .arg(&out_wasm)
            .output()
            .unwrap();
        assert_eq!(legacy_conflict.status.code(), Some(2));
        let legacy_err = String::from_utf8_lossy(&legacy_conflict.stderr);
        assert!(
            legacy_err.contains(&format!("--target={target_flag}"))
                && legacy_err.contains("--legacy"),
            "expected --legacy conflict error for {target_flag}, got: {legacy_err}"
        );

        let shared_conflict = Command::new(env!("CARGO_BIN_EXE_ae"))
            .arg("build")
            .arg(&source)
            .arg(format!("--target={target_val}"))
            .arg("--shared")
            .arg("-o")
            .arg(&out_wasm)
            .output()
            .unwrap();
        assert_eq!(shared_conflict.status.code(), Some(2));
        let shared_err = String::from_utf8_lossy(&shared_conflict.stderr);
        assert!(
            shared_err.contains(&format!("--target={target_flag}"))
                && shared_err.contains("--shared"),
            "expected --shared conflict error for {target_flag}, got: {shared_err}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

const STRUCT_ARRAY_AE: &str = "\
struct Pair {
    a: i64,
    b: i64,
}

fn eval_pair_array() -> i64 {
    let p: Pair = Pair { a: 10, b: 32 };
    var arr = [1, 2, 3];
    arr[1] = p.a + p.b;
    return arr[1] + arr[2];
}

fn main() {
    let total: i64 = eval_pair_array();
    if total == 45 {
        return;
    }
}
";

const ENUM_MATCH_AE: &str = "\
enum Kind {
    Zero,
    One,
}

enum Value {
    Empty,
    Num(i64),
    Pair(i64, i64),
}

fn score_kind(k: i64) -> i64 {
    var kind: Kind = Kind::One;
    if k == 0 {
        kind = Kind::Zero;
    }
    match kind {
        Kind::Zero => { return 10; }
        Kind::One => { return 20; }
    }
}

fn eval_enum() -> i64 {
    let v: Value = Value::Pair(15, 27);
    var out: i64 = 0;
    match v {
        Value::Empty => { out = 0; }
        Value::Num(x) => { out = x; }
        Value::Pair(x, y) => { out = x + y; }
    }
    return out + score_kind(1);
}

fn main() {
    let total: i64 = eval_enum();
    if total == 62 {
        return;
    }
}
";

fn assert_emit_wat_and_build_wasm(
    label: &str,
    filename: &str,
    source_text: &str,
    expected_func_count: usize,
    expected_has_memory: bool,
    expected_exports: &[&str],
) {
    let dir = temp_dir(label);
    let source = dir.join(filename);
    let out_wasm = dir.join("out.wasm");
    fs::write(&source, source_text).unwrap();

    let wat_out = Command::new(env!("CARGO_BIN_EXE_ae"))
        .arg("emit-wat")
        .arg(&source)
        .output()
        .unwrap();
    let wat_stderr = String::from_utf8_lossy(&wat_out.stderr);
    assert!(wat_out.status.success(), "emit-wat failed for {label}: {wat_stderr}");
    let wat = String::from_utf8(wat_out.stdout).unwrap();
    assert!(
        wat.starts_with("(module\n") && wat.trim_end().ends_with(')'),
        "expected `(module ...)` WAT output for {label}, got:\n{wat}"
    );
    assert!(
        wat.contains("(memory (export \"memory\") 1)")
            && wat.contains("(global $sp (mut i32) (i32.const 65536))"),
        "expected linear memory and $sp global in WAT for {label}, got:\n{wat}"
    );

    let build_out = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CC", "nonexistent_cc_binary")
        .arg("build")
        .arg(&source)
        .arg("--target=wasm32")
        .arg("-o")
        .arg(&out_wasm)
        .output()
        .unwrap();
    let build_stderr = String::from_utf8_lossy(&build_out.stderr);
    assert!(
        build_out.status.success(),
        "ae build --target=wasm32 failed for {label}: {build_stderr}"
    );
    let bytes = fs::read(&out_wasm).unwrap();
    assert!(
        bytes.starts_with(b"\0asm\x01\0\0\0"),
        "expected WebAssembly 1.0 magic+version header for {label}"
    );
    let summary = ae_codegen_wasm::validate_wasm_binary(&bytes)
        .unwrap_or_else(|e| panic!("wasm32 {label} binary failed structural validation: {e}"));
    assert_eq!(summary.func_count, expected_func_count);
    assert_eq!(summary.has_memory, expected_has_memory);
    let expected_export_names: Vec<String> =
        expected_exports.iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(summary.export_names, expected_export_names);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ae_emit_wat_and_build_wasm32_for_struct_and_fixed_array_program() {
    assert_emit_wat_and_build_wasm(
        "struct-array",
        "struct_array.ae",
        STRUCT_ARRAY_AE,
        2,
        true,
        &["fn#0", "main", "memory"],
    );
}

#[test]
fn ae_emit_wat_and_build_wasm32_for_enum_match_program() {
    assert_emit_wat_and_build_wasm(
        "enum-match",
        "enum_match.ae",
        ENUM_MATCH_AE,
        3,
        true,
        &["fn#0", "fn#1", "main", "memory"],
    );
}

#[test]
fn ae_build_target_wasm32_wasi_writes_wasm_with_start_export_without_c_compiler() {
    let dir = temp_dir("build-wasm32-wasi");
    let source = dir.join("loop_sum.ae");
    let out_wasm = dir.join("out.wasm");
    fs::write(&source, SCALAR_LOOP_AE).unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CC", "nonexistent_cc_binary")
        .arg("build")
        .arg(&source)
        .arg("--target=wasm32-wasi")
        .arg("-o")
        .arg(&out_wasm)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "ae build --target=wasm32-wasi failed: {stderr}"
    );
    let bytes = fs::read(&out_wasm).unwrap();
    assert!(
        bytes.starts_with(b"\0asm\x01\0\0\0"),
        "expected WebAssembly 1.0 magic+version header, got: {:?}",
        &bytes[..bytes.len().min(8)]
    );
    let summary = ae_codegen_wasm::validate_wasm_binary(&bytes)
        .expect("wasm32-wasi scalar loop binary must pass structural validation");
    assert_eq!(summary.func_count, 3);
    assert!(!summary.has_memory);
    assert_eq!(summary.export_names, vec!["fn#0", "main", "_start"]);
    assert!(
        bytes.windows(7).any(|w| w == b"\x06_start"),
        "expected length-prefixed `_start` export in wasm32-wasi binary"
    );

    let out_space = dir.join("out_space.wasm");
    let space = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CC", "nonexistent_cc_binary")
        .arg("build")
        .arg(&source)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg("-o")
        .arg(&out_space)
        .output()
        .unwrap();
    assert!(
        space.status.success(),
        "ae build --target wasm32-wasi failed: {}",
        String::from_utf8_lossy(&space.stderr)
    );
    assert_eq!(fs::read(&out_space).unwrap(), bytes);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ae_emit_wat_wasi_exports_start_and_memory() {
    let dir = temp_dir("emit-wat-wasi");
    let source = dir.join("struct_array.ae");
    fs::write(&source, STRUCT_ARRAY_AE).unwrap();

    let wat_out = Command::new(env!("CARGO_BIN_EXE_ae"))
        .arg("emit-wat")
        .arg("--wasi")
        .arg(&source)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&wat_out.stderr);
    assert!(wat_out.status.success(), "emit-wat --wasi failed: {stderr}");
    let wat = String::from_utf8(wat_out.stdout).unwrap();
    assert!(
        wat.contains("(export \"_start\""),
        "expected `(export \"_start\" ...)` in WAT, got:\n{wat}"
    );
    assert!(
        wat.contains("(export \"memory\""),
        "expected `(export \"memory\" ...)` in WAT when memory is used, got:\n{wat}"
    );

    let _ = fs::remove_dir_all(&dir);
}

const COMBINED_WASI_AE: &str = "\
struct Point {
    x: f64,
    y: f64,
}

enum Transform {
    Identity,
    Scale(f64),
    Translate(f64, f64),
}

fn dot_coords(ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    return ax * bx + ay * by;
}

fn transform_offset(kind: i64, a: f64, b: f64) -> f64 {
    var t: Transform = Transform::Identity;
    if kind == 1 {
        t = Transform::Scale(a);
    } else if kind == 2 {
        t = Transform::Translate(a, b);
    }
    match t {
        Transform::Identity => { return 1.0; }
        Transform::Scale(s) => { return s * 2.0; }
        Transform::Translate(dx, dy) => { return dx + dy; }
    }
}

fn evaluate(x: f64, y: f64) -> f64 {
    let base: Point = Point { x: x, y: y };
    var factors = [1.0, 2.0, 3.0];
    factors[1] = transform_offset(1, 2.5, 0.0);
    let delta: f64 = transform_offset(2, 0.5, 1.5);
    return dot_coords(base.x, base.y, factors[1], delta) + factors[2];
}

fn main() {
    let score: f64 = evaluate(2.0, 4.0);
    if score > 0.0 {
        return;
    }
}
";

#[test]
fn ae_build_target_wasm32_wasi_combined_program_exports_start_and_memory() {
    let dir = temp_dir("build-wasm32-wasi-combined");
    let source = dir.join("combined.ae");
    let out_wasm = dir.join("out.wasm");
    fs::write(&source, COMBINED_WASI_AE).unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CC", "nonexistent_cc_binary")
        .arg("build")
        .arg(&source)
        .arg("--target=wasm32-wasi")
        .arg("-o")
        .arg(&out_wasm)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "ae build --target=wasm32-wasi failed: {stderr}"
    );

    let bytes = fs::read(&out_wasm).unwrap();
    assert!(
        bytes.starts_with(b"\0asm\x01\0\0\0"),
        "expected WebAssembly 1.0 magic+version header, got: {:?}",
        &bytes[..bytes.len().min(8)]
    );
    let summary = ae_codegen_wasm::validate_wasm_binary(&bytes)
        .expect("combined wasm32-wasi binary must pass structural validation");
    assert!(summary.has_memory, "expected linear memory in combined binary");
    assert!(
        summary.export_names.iter().any(|n| n == "_start"),
        "expected `_start` export, got: {:?}",
        summary.export_names
    );
    assert!(
        summary.export_names.iter().any(|n| n == "memory"),
        "expected `memory` export, got: {:?}",
        summary.export_names
    );

    let _ = fs::remove_dir_all(&dir);
}
