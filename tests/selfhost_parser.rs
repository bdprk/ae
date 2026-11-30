//! M7.2.02: the self-hosted AE parser (`selfhost/parser.ae`) must produce the
//! same normalized syntax tree as the Rust reference (`ae_syntax::ast_dump`,
//! exposed as `ae emit-ast`). This pins representative sources in-process
//! through the interpreter; the full 590-file corpus sweep on every backend
//! lives in `scripts/parser_parity.py` (CI runs the legacy and pure sweeps).

use ae_compiler::ast_dump;
use ae_compiler::frontend::{interpret_path_with_args, PackageImports};
use std::path::{Path, PathBuf};

fn repo_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn norm(s: &str) -> String {
    s.replace("\r\n", "\n").trim_end().to_owned()
}

/// Run the AE parser over `target` through the interpreter and return its dump
/// together with the exit code.
fn ae_parser_dump(target: &Path) -> (String, u8) {
    let parser = repo_path("selfhost/parser.ae");
    let imports = PackageImports::new();
    let args = vec![parser.display().to_string(), target.display().to_string()];
    let (out, code) = interpret_path_with_args(&parser, &imports, &args)
        .unwrap_or_else(|e| panic!("AE parser failed on {}: {}", target.display(), e.1));
    (out, code)
}

fn assert_matches(source: &str, target: &Path) {
    let want = ast_dump(target.to_string_lossy().as_ref(), source)
        .unwrap_or_else(|error| panic!("reference parse of {}: {}", target.display(), error));
    let (got, code) = ae_parser_dump(target);
    assert_eq!(code, 0, "AE parser exited {code} on {}", target.display());
    assert_eq!(
        norm(&want),
        norm(&got),
        "syntax tree diverged for {}",
        target.display()
    );
}

#[test]
fn selfhost_parser_matches_the_rust_syntax_tree() {
    // The interpreter walks the parser's recursive descent, so it needs more
    // stack than the default test thread carries (the CLI runs it on the main
    // thread). Give the worker a generous stack.
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(run)
        .expect("spawn parser worker")
        .join()
        .expect("parser worker");
}

fn run() {
    // A synthetic source exercising every declaration kind (struct, enum with
    // payloads, trait, impl, generics with bounds, derive/repr/no_mangle
    // attributes, pub, unsafe, extern "C") and every statement and expression
    // form the dumper spells out.
    let synthetic = r#"use "std/core/print.ae";

#[derive(Copy)]
pub struct Pair {
    left: i64,
    right: i64,
}

#[repr(C)]
struct Wrapper { value: i64 }

enum Shape {
    Circle(f64),
    Empty(),
    Plain,
}

trait Area[T] {
    fn area(shape: T) -> f64;
}

impl Area for Pair {
    fn total(&mut self) -> i64 {
        return 1;
    }
}

unsafe fn helper_unused() -> i64 { return 1; }

#[no_mangle]
extern "C" fn exported(ptr: *mut i64) -> i64 {
    let value = ptr;
    return value;
}

fn compute[T: Area + Copy](first: i64, var second: i64) -> i64 {
    var total = first + second;
    second += 1;
    total -= 2;
    print(total);
    assert(total > 0);
    if total > 10 { total = 10; } else if total < 0 { total = 0; } else { total = 5; }
    while total > 3 {
        if total > 100 { break; }
        continue;
    }
    for i in 0..3 { total = total + i; }
    for item in values { total = total + item; }
    match total {
        Shape::Plain => { total = 1; }
        _ => { total = total + 1; }
    }
    unsafe { total = total + 1; }
    let atom = 3;
    let negative = -atom;
    let negated = !atom;
    let sum = atom + 1 * 2 / 3 % 4;
    let logic = atom < 1 || atom > 2 && atom == 3 ^ 4 | 5 & 6 << 1 >> 2;
    let grouped = (atom);
    let unit = ();
    let array = [1, 2, 3];
    let vector = vec[1, 2];
    let text = "hello";
    let single = 'c';
    let pair = Pair { left: 1, right: 2 };
    let call = take(1, 2);
    let indexed = array[0];
    let field = pair.left;
    let cast = atom as f64;
    let pointer = &atom as *const i64;
    let closure = |x: i64| -> i64 { x };
    let borrowing = takes(&atom, &mut second);
    let borrowed_field = takes(&pair.left);
    let borrowed_index = takes(&array[1]);
    let bracketed = compute[i64](1, 2);
    let specialized_struct = Wrapper[i64] { value: 1 };
    let qualified = Shape::Circle(1.0);
    return total;
}

fn main() {
    print(compute(1, 2));
}
"#;
    let dir = std::env::temp_dir().join(format!("ae_selfhost_parser_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let synthetic_path = dir.join("synthetic.ae");
    std::fs::write(&synthetic_path, synthetic).expect("write synthetic");
    assert_matches(synthetic, &synthetic_path);

    // Real corpus fixtures spanning every declaration kind, control flow and
    // expression shape the dumper renders.
    for rel in [
        "examples/hello.ae",
        "examples/traits.ae",
        "examples/enums.ae",
        "examples/closures.ae",
        "tests/run/parse_float.ae",
        "tests/run/f32_char_unit_ptr_usize.ae",
        "tests/run/regex_helpers.ae",
        "tests/run/first_class_closures.ae",
        "tests/run/place_borrow_arguments.ae",
        "tests/run/nested_vectors.ae",
        "tests/run/json_helpers.ae",
        "tests/run/ini_config.ae",
    ] {
        let path = repo_path(rel);
        let source = std::fs::read_to_string(&path).expect("read fixture");
        assert_matches(&source, &path);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn selfhost_parser_reports_the_reference_error_line() {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(run_error_case)
        .expect("spawn parser worker")
        .join()
        .expect("parser worker");
}

fn run_error_case() {
    let broken = "fn main() {\n    let x = ;\n}\n";
    let dir = std::env::temp_dir().join(format!("ae_selfhost_parser_err_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("broken.ae");
    std::fs::write(&path, broken).expect("write broken");
    let want = ast_dump(path.to_string_lossy().as_ref(), broken)
        .expect_err("the reference must reject this source");
    let (got, code) = ae_parser_dump(&path);
    assert_eq!(code, 1, "AE parser must exit 1 on a rejected source");
    assert_eq!(norm(&want), norm(&got), "error line diverged");
    let _ = std::fs::remove_dir_all(&dir);
}
