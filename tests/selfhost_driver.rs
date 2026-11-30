//! M7.2.06: the self-hosted AE codegen driver (`selfhost/driver.ae`) must
//! lower core AE programs to valid C11, compile them with the host C compiler
//! via `run_command`, and produce native binaries whose stdout and exit codes
//! match the Rust reference (`ae_compiler`).

use ae_compiler::frontend::{interpret_path_with_args, PackageImports};
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn norm(s: &str) -> String {
    s.replace("\r\n", "\n")
}

fn run_driver(args: &[String]) -> (String, u8) {
    let driver = repo_path("selfhost/driver.ae");
    let imports = PackageImports::new();
    let mut full_args = vec![driver.display().to_string()];
    full_args.extend(args.iter().cloned());
    interpret_path_with_args(&driver, &imports, &full_args)
        .unwrap_or_else(|e| panic!("AE driver failed on {:?}: {}", args, e.1))
}

fn build_and_run_via_driver(target: &Path, out_exe: &Path) -> (String, i32) {
    let (out, code) = run_driver(&[
        "build".to_owned(),
        target.display().to_string(),
        "-o".to_owned(),
        out_exe.display().to_string(),
    ]);
    assert_eq!(
        code, 0,
        "selfhost/driver.ae build failed on {}:\n{}",
        target.display(),
        out
    );
    assert!(
        out_exe.exists(),
        "selfhost/driver.ae did not produce {}",
        out_exe.display()
    );
    let ran = Command::new(out_exe)
        .output()
        .unwrap_or_else(|e| panic!("failed to execute {}: {e}", out_exe.display()));
    let stdout = String::from_utf8_lossy(&ran.stdout).into_owned();
    let status = ran.status.code().unwrap_or(-1);
    (stdout, status)
}

fn run_reference(target: &Path) -> (String, i32) {
    let imports = PackageImports::new();
    let args = vec![target.display().to_string()];
    let (out, code) = interpret_path_with_args(target, &imports, &args)
        .unwrap_or_else(|e| panic!("reference failed on {}: {}", target.display(), e.1));
    (out, i32::from(code))
}

#[test]
fn selfhost_driver_builds_and_runs_core_programs_with_parity() {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(run_parity_suite)
        .expect("spawn driver worker")
        .join()
        .expect("driver worker");
}

fn run_parity_suite() {
    let dir = std::env::temp_dir().join(format!("ae_selfhost_driver_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };

    // Synthetic program exercising functions, locals, arithmetic, control flow,
    // strings, structs + impl methods, enums + match, vectors, prints, returns.
    let synthetic = r#"struct Accum {
    total: i64,
    label: string,
}

impl Accum {
    fn new(label: string) -> Self {
        return Self { total: 0, label: label };
    }
    fn add(&mut self, n: i64) -> i64 {
        self.total += n;
        return self.total;
    }
    fn describe(&self) -> string {
        return self.label + "=" + to_string(self.total);
    }
}

enum Op {
    Add(i64),
    Stop,
}

fn apply(acc: &mut Accum, op: Op) -> bool {
    match op {
        Op::Add(v) => {
            let _t = acc.add(v);
            return true;
        }
        Op::Stop => {
            return false;
        }
    }
}

fn fib(n: i64) -> i64 {
    if n <= 1 { return n; }
    return fib(n - 1) + fib(n - 2);
}

fn main() {
    var acc = Accum::new("sum");
    for i in 1..6 {
        if i == 3 { continue; }
        let _ok = apply(&mut acc, Op::Add(i));
    }
    let _stop = apply(&mut acc, Op::Stop);
    print(acc.describe());
    print(fib(7));
    var xs = vec[10, 20];
    push(xs, 30);
    var vsum = 0;
    for x in xs { vsum += x; }
    print(vsum);
    print("utf8: 中文");
}
"#;
    let synth_path = dir.join("synthetic.ae");
    std::fs::write(&synth_path, synthetic).expect("write synthetic");
    let synth_exe = dir.join(format!("synthetic{exe_suffix}"));
    let (want_out, want_rc) = run_reference(&synth_path);
    let (got_out, got_rc) = build_and_run_via_driver(&synth_path, &synth_exe);
    assert_eq!(got_rc, want_rc, "exit code mismatch on synthetic");
    assert_eq!(norm(&got_out), norm(&want_out), "stdout mismatch on synthetic");

    for (idx, rel) in [
        "examples/hello.ae",
        "examples/arithmetic.ae",
        "examples/control-flow.ae",
        "examples/functions.ae",
        "examples/loops.ae",
        "examples/strings.ae",
        "examples/methods.ae",
        "examples/enums.ae",
        "examples/vectors.ae",
        "tests/run/struct_borrow.ae",
        "tests/run/struct_mut_borrow.ae",
        "tests/run/owned_string_fields.ae",
        "tests/run/owned_struct_return.ae",
        "tests/run/nested_field_stores.ae",
        "tests/run/self_type.ae",
    ]
    .iter()
    .enumerate()
    {
        let fixture = repo_path(rel);
        let out_exe = dir.join(format!("fixture_{idx}{exe_suffix}"));
        let (want_out, want_rc) = run_reference(&fixture);
        let (got_out, got_rc) = build_and_run_via_driver(&fixture, &out_exe);
        assert_eq!(got_rc, want_rc, "exit code mismatch on {rel}");
        assert_eq!(norm(&got_out), norm(&want_out), "stdout mismatch on {rel}");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn selfhost_driver_emits_c11_and_runs_programs_directly() {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(run_emit_and_direct_checks)
        .expect("spawn driver worker")
        .join()
        .expect("driver worker");
}

fn run_emit_and_direct_checks() {
    let hello = repo_path("examples/hello.ae");
    let (c_src, emit_code) = run_driver(&["emit-c".to_owned(), hello.display().to_string()]);
    assert_eq!(emit_code, 0, "emit-c must succeed on hello.ae");
    assert!(c_src.contains("int main(void)"), "emitted C11 must define main");
    assert!(
        c_src.contains("ae_print_i64((int64_t)(INT64_C(42)))"),
        "emitted C11 must lower print(42)"
    );

    let (run_out, run_code) = run_driver(&["run".to_owned(), hello.display().to_string()]);
    assert_eq!(run_code, 0, "driver run hello.ae must exit 0");
    assert_eq!(norm(&run_out), "42\n", "driver run hello.ae stdout");

    let missing = repo_path("examples/__does_not_exist__.ae");
    let (_, missing_code) = run_driver(&["emit-c".to_owned(), missing.display().to_string()]);
    assert_eq!(missing_code, 1, "missing file must exit 1");

    let dir = std::env::temp_dir().join(format!("ae_selfhost_driver_err_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let broken = dir.join("broken.ae");
    std::fs::write(&broken, "fn main() { let x = ; }\n").expect("write broken");
    let (err_out, err_code) = run_driver(&["emit-c".to_owned(), broken.display().to_string()]);
    assert_eq!(err_code, 1, "syntax error must exit 1");
    assert!(
        err_out.contains("compile error:"),
        "expected compile error message, got: {err_out}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
