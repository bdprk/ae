use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ae-pure-mir-opt-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_ae(args: &[&str], path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ae"))
        .args(args)
        .arg(path)
        .output()
        .unwrap()
}

const LEAF_AND_ARITH_AE: &str = "\
fn add_one(x: i64) -> i64 {
    return x + 1;
}

fn affine(x: i64) -> i64 {
    let t: i64 = (x + 0) * 1;
    let u: i64 = add_one(t);
    return u * 2;
}

fn main() {
    let c: i64 = affine(10);
    var acc: i64 = 0;
    var i: i64 = 0;
    while i < 4 {
        acc = acc + affine(i);
        i = i + 1;
    }
    print(c + acc);
}
";

#[test]
fn small_leaf_helpers_and_arithmetic_match_pure_and_legacy_and_emit_wat() {
    let dir = temp_dir("leaf-arith");
    let source = dir.join("leaf_arith.ae");
    fs::write(&source, LEAF_AND_ARITH_AE).unwrap();

    let pure_run = run_ae(&["run", "--pure"], &source);
    assert!(
        pure_run.status.success(),
        "ae run --pure failed: {}",
        String::from_utf8_lossy(&pure_run.stderr)
    );

    let legacy_run = run_ae(&["run", "--legacy"], &source);
    assert!(
        legacy_run.status.success(),
        "ae run --legacy failed: {}",
        String::from_utf8_lossy(&legacy_run.stderr)
    );

    let pure_stdout = String::from_utf8_lossy(&pure_run.stdout);
    let legacy_stdout = String::from_utf8_lossy(&legacy_run.stdout);
    assert_eq!(pure_stdout, legacy_stdout);
    // affine(10) = 22; affine(0..4) = 2 + 4 + 6 + 8 = 20; total = 42
    assert_eq!(pure_stdout.trim(), "42");

    let wat_source = dir.join("leaf_arith_wat.ae");
    fs::write(
        &wat_source,
        "\
fn add_one(x: i64) -> i64 {
    return x + 1;
}

fn affine(x: i64) -> i64 {
    let t: i64 = (x + 0) * 1;
    let u: i64 = add_one(t);
    return u * 2;
}

fn main() {
    let c: i64 = affine(10);
    var acc: i64 = 0;
    var i: i64 = 0;
    while i < 4 {
        acc = acc + affine(i);
        i = i + 1;
    }
    if c + acc == 42 {
        return;
    }
}
",
    )
    .unwrap();

    let wat_out = run_ae(&["emit-wat"], &wat_source);
    assert!(
        wat_out.status.success(),
        "ae emit-wat failed: {}",
        String::from_utf8_lossy(&wat_out.stderr)
    );
    let wat = String::from_utf8(wat_out.stdout).unwrap();
    assert!(
        wat.starts_with("(module\n") && wat.trim_end().ends_with(')'),
        "expected valid `(module ...)` WAT output, got:\n{wat}"
    );
    assert!(
        wat.contains("(func $main") && wat.contains("(export \"main\""),
        "expected lowered main function and export in WAT, got:\n{wat}"
    );
    assert!(
        !wat.contains("call $add_one"),
        "expected `add_one` to be inlined into callers in WAT, got:\n{wat}"
    );

    let out_wasm = dir.join("leaf_arith.wasm");
    let wasm_build = Command::new(env!("CARGO_BIN_EXE_ae"))
        .env("AE_CC", "nonexistent_cc_binary")
        .arg("build")
        .arg(&wat_source)
        .arg("--target=wasm32")
        .arg("-o")
        .arg(&out_wasm)
        .output()
        .unwrap();
    assert!(
        wasm_build.status.success(),
        "ae build --target=wasm32 failed: {}",
        String::from_utf8_lossy(&wasm_build.stderr)
    );
    let bytes = fs::read(&out_wasm).unwrap();
    assert!(
        bytes.starts_with(b"\0asm\x01\0\0\0"),
        "expected valid wasm magic+version header"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn trapping_overflow_and_div_by_zero_still_trap_after_pure_mir_opt() {
    let dir = temp_dir("traps");

    let overflow_src = dir.join("overflow_trap.ae");
    fs::write(
        &overflow_src,
        "\
fn inc(x: i64) -> i64 {
    return x + 1;
}

fn main() {
    let hi: i64 = 9223372036854775807;
    let res: i64 = inc(hi);
    print(res);
}
",
    )
    .unwrap();

    for (idx, flag) in ["--pure", "--legacy"].iter().enumerate() {
        let exe = dir.join(format!("overflow_{idx}.exe"));
        let build = Command::new(env!("CARGO_BIN_EXE_ae"))
            .args(["build", flag])
            .arg(&overflow_src)
            .arg("-o")
            .arg(&exe)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "expected overflow program to compile under {flag}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&exe).output().unwrap();
        assert!(
            !run.status.success(),
            "expected overflow to trap at runtime under {flag}, but exited with status {:?}, stdout={:?}",
            run.status,
            String::from_utf8_lossy(&run.stdout)
        );
    }

    let div_zero_src = dir.join("div_zero_trap.ae");
    fs::write(
        &div_zero_src,
        "\
fn div_val(a: i64, b: i64) -> i64 {
    return a / b;
}

fn main() {
    let res: i64 = div_val(10, 0);
    print(res);
}
",
    )
    .unwrap();

    for (idx, flag) in ["--pure", "--legacy"].iter().enumerate() {
        let exe = dir.join(format!("div_zero_{idx}.exe"));
        let build = Command::new(env!("CARGO_BIN_EXE_ae"))
            .args(["build", flag])
            .arg(&div_zero_src)
            .arg("-o")
            .arg(&exe)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "expected div-by-zero program to compile under {flag}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&exe).output().unwrap();
        assert!(
            !run.status.success(),
            "expected div-by-zero to trap at runtime under {flag}, but exited with status {:?}, stdout={:?}",
            run.status,
            String::from_utf8_lossy(&run.stdout)
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unreachable_and_fully_inlined_helpers_are_pruned_from_c_and_wat() {
    let dir = temp_dir("prune-helpers");
    let source = dir.join("prune_helpers.ae");
    fs::write(
        &source,
        "\
fn unreachable_dead_helper(x: i64) -> i64 {
    return x * 17 + 3;
}

fn inlined_leaf_helper(x: i64) -> i64 {
    return x + 1;
}

fn main() {
    let a: i64 = inlined_leaf_helper(41);
    print(a);
}
",
    )
    .unwrap();

    let pure_run = run_ae(&["run", "--pure"], &source);
    assert!(
        pure_run.status.success(),
        "ae run --pure failed: {}",
        String::from_utf8_lossy(&pure_run.stderr)
    );

    let legacy_run = run_ae(&["run", "--legacy"], &source);
    assert!(
        legacy_run.status.success(),
        "ae run --legacy failed: {}",
        String::from_utf8_lossy(&legacy_run.stderr)
    );

    let pure_stdout = String::from_utf8_lossy(&pure_run.stdout);
    let legacy_stdout = String::from_utf8_lossy(&legacy_run.stdout);
    assert_eq!(pure_stdout, legacy_stdout);
    assert_eq!(pure_stdout.trim(), "42");

    let c_out = run_ae(&["emit-pure-c"], &source);
    assert!(
        c_out.status.success(),
        "ae emit-pure-c failed: {}",
        String::from_utf8_lossy(&c_out.stderr)
    );
    let c_src = String::from_utf8(c_out.stdout).unwrap();
    // User functions are emitted as `ae_fn_fn_<id>` (the source spelling is
    // not in the C text), so the assertion is on the definitions, not names.
    assert!(
        !c_src.lines().any(|line| line.starts_with("int64_t ae_fn_fn_")),
        "expected the unreachable and fully-inlined helpers to be pruned from Pure-MIR C11, got:\n{c_src}"
    );

    let wat_source = dir.join("prune_helpers_wat.ae");
    fs::write(
        &wat_source,
        "\
fn unreachable_dead_helper(x: i64) -> i64 {
    return x * 17 + 3;
}

fn inlined_leaf_helper(x: i64) -> i64 {
    return x + 1;
}

fn main() {
    let a: i64 = inlined_leaf_helper(41);
    if a == 42 {
        return;
    }
}
",
    )
    .unwrap();

    let wat_out = run_ae(&["emit-wat"], &wat_source);
    assert!(
        wat_out.status.success(),
        "ae emit-wat failed: {}",
        String::from_utf8_lossy(&wat_out.stderr)
    );
    let wat = String::from_utf8(wat_out.stdout).unwrap();
    assert!(
        wat.contains("(func $main") && wat.contains("(export \"main\""),
        "expected lowered main function and export in WAT, got:\n{wat}"
    );
    // Helper bodies are `$fn_<id>` in WAT; only the exported `$main` remains.
    assert!(
        !wat.contains("(func $fn_"),
        "expected the unreachable and fully-inlined helpers to be pruned from WAT, got:\n{wat}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn function_value_references_survive_pruning() {
    let dir = temp_dir("prune-callback");
    let source = dir.join("prune_callback.ae");
    fs::write(
        &source,
        "\
fn triple(x: i64) -> i64 {
    return x * 3;
}

fn apply(f: fn(i64) -> i64, x: i64) -> i64 {
    return f(x);
}

fn main() {
    print(apply(triple, 14));
}
",
    )
    .unwrap();

    let pure_run = run_ae(&["run", "--pure"], &source);
    assert!(
        pure_run.status.success(),
        "ae run --pure failed: {}",
        String::from_utf8_lossy(&pure_run.stderr)
    );

    let legacy_run = run_ae(&["run", "--legacy"], &source);
    assert!(
        legacy_run.status.success(),
        "ae run --legacy failed: {}",
        String::from_utf8_lossy(&legacy_run.stderr)
    );

    let pure_stdout = String::from_utf8_lossy(&pure_run.stdout);
    let legacy_stdout = String::from_utf8_lossy(&legacy_run.stdout);
    assert_eq!(pure_stdout, legacy_stdout);
    assert_eq!(pure_stdout.trim(), "42");

    // `triple` is referenced only as a function value, so the pruning pass
    // must keep its body; a pruned body would leave `apply` with a dangling
    // function pointer and fail the run above.
    let c_out = run_ae(&["emit-pure-c"], &source);
    assert!(
        c_out.status.success(),
        "ae emit-pure-c failed: {}",
        String::from_utf8_lossy(&c_out.stderr)
    );
    let c_src = String::from_utf8(c_out.stdout).unwrap();
    let definitions = c_src
        .lines()
        .filter(|line| line.starts_with("int64_t ae_fn_fn_") && line.ends_with(" {"))
        .count();
    assert_eq!(
        definitions, 2,
        "expected the callback and its caller to survive pruning, got:\n{c_src}"
    );

    let _ = fs::remove_dir_all(&dir);
}
