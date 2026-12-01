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

/// C011: a shift count at or past the bit width traps with its position; a
/// negative count does too. (A masked shift was x86-only wrapping semantics.)
#[test]
fn c011_shift_count_out_of_range_traps() {
    let dir = case_dir("c011");
    let path = write_case(&dir, "c011.ae", "fn main() { var n = 1; var k = 64; print(n << k); }\n");
    let out = run(&[std::ffi::OsStr::new("run"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(normalized(&out.stderr), "ae:1:44: shift count out of range\n");
}

/// C012: `as` between integer widths truncates two's complement; a constant
/// operand outside the destination range is a compile-time diagnostic.
#[test]
fn c012_integer_cast_truncates() {
    let dir = case_dir("c012");
    let path = write_case(&dir, "c012.ae", "fn main() { var v = 300; print(v as u8); var w = -1; print(w as u8); }\n");
    let out = run(&[std::ffi::OsStr::new("run"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(normalized(&out.stdout), "44\n255\n");
    let constant = write_case(&dir, "c012b.ae", "fn main() { print(300 as u8); }\n");
    let rejected = run(&[std::ffi::OsStr::new("check"), constant.as_os_str()]);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(normalized(&rejected.stderr).contains("out of range for 'u8'"), "{}", normalized(&rejected.stderr));
}

/// C013: binary operands and call arguments evaluate left to right.
#[test]
fn c013_evaluation_order_is_left_to_right() {
    let dir = case_dir("c013");
    let path = write_case(
        &dir,
        "c013.ae",
        "fn side(v: i64) -> i64 { print(v); return v; }\nfn main() { let s = side(1) + side(2); print(s); }\n",
    );
    let out = run(&[std::ffi::OsStr::new("run"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(normalized(&out.stdout), "1\n2\n3\n");
}

/// C014: `?` propagation releases the locals live at the early return
/// exactly once (a `Drop` guard prints once) before the error is published.
#[test]
fn c014_question_propagation_drops_locals_once() {
    let dir = case_dir("c014");
    let path = write_case(
        &dir,
        "c014.ae",
        "struct Guard { id: i64 }\nimpl Drop for Guard {\n    fn drop(&mut self) -> i64 {\n        print(self.id);\n        return 0;\n    }\n}\nfn fail() -> IntResult {\n    return IntResult::Err(\"boom\");\n}\nfn work() -> IntResult {\n    let g = Guard { id: 7 };\n    let v = fail()?;\n    return IntResult::Ok(v);\n}\nfn main() {\n    match work() {\n        IntResult::Ok(v) => { print(v); }\n        IntResult::Err(reason) => { print(reason); }\n    }\n}\n",
    );
    let out = run(&[std::ffi::OsStr::new("run"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(normalized(&out.stdout), "7\nboom\n");
}

/// C015: edition 2026 accepts only the canonical container spellings; a 0.x
/// package keeps the lowercase spelling without an error.
#[test]
fn c015_edition_2026_requires_canonical_containers() {
    let dir = case_dir("c015");
    for (name, edition, source) in [
        ("new", "2026", "fn f(v: vec[i64]) -> i64 { return len(v); }\nfn main() { print(f(vec[1])); }\n"),
        ("old", "0.2", "fn f(v: vec[i64]) -> i64 { return len(v); }\nfn main() { print(f(vec[1])); }\n"),
    ] {
        let package = dir.join(name);
        fs::create_dir_all(package.join("src")).unwrap();
        fs::write(package.join("ae.toml"), format!(
            "[package]\nname = '{name}'\nversion = '0.1.0'\nedition = '{edition}'\nae = '0.1'\n"
        )).unwrap();
        fs::write(package.join("src").join("main.ae"), source).unwrap();
    }
    let rejected = run(&[std::ffi::OsStr::new("check"), dir.join("new").as_os_str()]);
    assert_eq!(rejected.status.code(), Some(1));
    let text = normalized(&rejected.stderr);
    assert!(text.contains("edition 2026"), "{text}");
    assert!(text.contains("Vec[T]"), "{text}");
    let accepted = run(&[std::ffi::OsStr::new("check"), dir.join("old").as_os_str()]);
    assert_eq!(accepted.status.code(), Some(0), "{}", normalized(&accepted.stderr));
}

/// C016: partial moves are field-granular for a local struct with no Drop:
/// two owned fields can move one at a time and disjoint Copy fields stay
/// readable after each move.
#[test]
fn c016_partial_field_moves_keep_disjoint_fields() {
    let dir = case_dir("c016");
    let path = write_case(
        &dir,
        "c016.ae",
        "struct Pair { first: string, second: string, id: i64 }\nfn main() {\n    let pair = Pair { first: \"alpha\", second: \"beta\", id: 3 };\n    let first = pair.first;\n    let second = pair.second;\n    print(first);\n    print(second);\n    print(pair.id);\n}\n",
    );
    let out = run(&[std::ffi::OsStr::new("run"), path.as_os_str()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(normalized(&out.stdout), "alpha\nbeta\n3\n");
}

/// C017: `Bytes` is a nominal struct over `Vec[u8]`: a value does not
/// interchange with `Vec[u8]` or `String`, and the checked conversion keeps
/// the UTF-8 boundary.
#[test]
fn c017_bytes_is_nominal_and_utf8_checked() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for (case, expected) in [
        ("bytes_not_vec.ae", "the annotation says Vec[u8], but the initializer is Bytes"),
        ("bytes_not_string.ae", "the annotation says string, but the initializer is Bytes"),
    ] {
        let path = root.join("tests").join("ui").join(case);
        let out = run(&[std::ffi::OsStr::new("check"), path.as_os_str()]);
        assert_eq!(out.status.code(), Some(1), "{case}: {}", normalized(&out.stderr));
        let stderr = normalized(&out.stderr);
        assert!(stderr.contains(expected), "{case}: expected '{expected}', got {stderr}");
    }

    let fixture = root.join("tests").join("run").join("bytes_nominal.ae");
    let out = run(&[std::ffi::OsStr::new("run"), fixture.as_os_str()]);
    assert_eq!(out.status.code(), Some(0), "{}", normalized(&out.stderr));
    assert_eq!(normalized(&out.stdout), "true\n2\nhi\nfalse\ninvalid UTF-8\n");
}
