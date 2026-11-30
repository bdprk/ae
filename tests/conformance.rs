//! Versioned conformance cases (M8.1.01).
//!
//! Every frozen observable behavior of the language and toolchain maps to a
//! numbered case here. `docs/conformance.md` is the registry: it lists each
//! id, what it freezes, and the case that pins it. Adding or changing a
//! frozen behavior requires a new case id and a registry entry; the cases
//! themselves must not be edited to accept a different observable outcome.
//!
//! The cases drive the public CLI, because that is what a user (or a
//! downstream build script) observes: exit codes, stdout, stderr text, and
//! the JSON diagnostic shape.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn case_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ae-conformance-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_case(dir: &Path, name: &str, source: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, source).unwrap();
    path
}

fn run(args: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ae")).args(args).output().unwrap()
}

fn normalized(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

/// C001: a successful `run` prints the computed value and exits 0.
#[test]
fn c001_run_prints_and_exits_zero() {
    let dir = case_dir("c001");
    let path = write_case(&dir, "c001.ae", "fn main() { print(1 + 2); }\n");
    let out = run(&[std::ffi::OsStr::new("run"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(normalized(&out.stdout), "3\n");
    assert_eq!(normalized(&out.stderr), "");
}

/// C002: signed integer overflow traps with its source position and exit 1.
#[test]
fn c002_integer_overflow_traps() {
    let dir = case_dir("c002");
    let path = write_case(&dir, "c002.ae", "fn main() { print(9223372036854775807 + 1); }\n");
    let out = run(&[std::ffi::OsStr::new("run"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(normalized(&out.stderr), "ae:1:39: integer overflow\n");
}

/// C003: division by zero traps with its source position and exit 1.
#[test]
fn c003_division_by_zero_traps() {
    let dir = case_dir("c003");
    let path = write_case(&dir, "c003.ae", "fn main() { print(7 / 0); }\n");
    let out = run(&[std::ffi::OsStr::new("run"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(normalized(&out.stderr), "ae:1:21: division by zero\n");
}

/// C004: an out-of-bounds vector index traps with its source position.
#[test]
fn c004_index_out_of_bounds_traps() {
    let dir = case_dir("c004");
    let path = write_case(&dir, "c004.ae", "fn main() { let v = vec[1, 2]; print(v[5]); }\n");
    let out = run(&[std::ffi::OsStr::new("run"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(normalized(&out.stderr), "ae:1:39: array index out of bounds\n");
}

/// C005: slicing a string inside a UTF-8 character traps.
#[test]
fn c005_utf8_split_traps() {
    let dir = case_dir("c005");
    let path = write_case(&dir, "c005.ae", "fn main() { let s = \"héllo\"; print(slice(s, 2, 4)); }\n");
    let out = run(&[std::ffi::OsStr::new("run"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(normalized(&out.stderr), "ae:1:36: string index splits a UTF-8 character\n");
}

/// C006: a rejected program reports `ae: <path>:<line>:<column>: <message>`
/// and exits 1 without emitting an executable.
#[test]
fn c006_rejected_program_diagnostic_shape() {
    let dir = case_dir("c006");
    let path = write_case(&dir, "c006.ae", "fn main() { print(undefined_name); }\n");
    let out = run(&[std::ffi::OsStr::new("check"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = normalized(&out.stderr);
    assert!(stderr.starts_with("ae: "), "{stderr}");
    assert!(stderr.contains(":1:19: "), "{stderr}");
    assert!(stderr.contains("undefined_name"), "{stderr}");
}

/// C007: `check --json` prints one JSON array whose entries carry the file,
/// line, column, message and byte range.
#[test]
fn c007_json_diagnostics_shape() {
    let dir = case_dir("c007");
    let path = write_case(&dir, "c007.ae", "fn main() { print(undefined_name); }\n");
    let out = run(&[std::ffi::OsStr::new("check"), std::ffi::OsStr::new("--json"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(1));
    let stdout = normalized(&out.stdout);
    assert!(stdout.starts_with('['), "{stdout}");
    for key in ["\"file\":", "\"line\":", "\"column\":", "\"message\":", "\"byte_start\":", "\"byte_end\":", "\"code\":"] {
        assert!(stdout.contains(key), "missing {key}: {stdout}");
    }
}

/// C008: command-line misuse exits 2 (not 1) so scripts can tell it apart
/// from a rejected program.
#[test]
fn c008_usage_errors_exit_two() {
    let out = run(&[std::ffi::OsStr::new("definitely-not-a-command")]);
    assert_eq!(out.status.code(), Some(2));
    assert!(normalized(&out.stderr).starts_with("ae: "), "{}", normalized(&out.stderr));
}

/// C009: a non-exhaustive `match` is rejected and names the uncovered
/// variant.
#[test]
fn c009_match_exhaustiveness_diagnostic() {
    let dir = case_dir("c009");
    let path = write_case(
        &dir,
        "c009.ae",
        "enum Shape { Circle, Square }\nfn main() {\n    let s = Shape::Circle;\n    match s {\n        Shape::Circle => { print(1); }\n    }\n}\n",
    );
    let out = run(&[std::ffi::OsStr::new("check"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = normalized(&out.stderr);
    assert!(stderr.contains("match is not exhaustive: 'Shape::Square' is not handled"), "{stderr}");
}

/// C010: owned values are released in reverse declaration order at scope
/// exit.
#[test]
fn c010_drop_order_is_reverse_declaration() {
    let dir = case_dir("c010");
    let path = write_case(
        &dir,
        "c010.ae",
        "struct Guard { id: i64 }\nimpl Drop for Guard {\n    fn drop(&mut self) -> i64 {\n        print(self.id);\n        return 0;\n    }\n}\nfn main() {\n    let a = Guard { id: 1 };\n    let b = Guard { id: 2 };\n    print(0);\n}\n",
    );
    let out = run(&[std::ffi::OsStr::new("run"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(normalized(&out.stdout), "0\n2\n1\n");
}
