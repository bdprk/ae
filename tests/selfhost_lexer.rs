//! M7.2.01: the self-hosted AE lexer (`selfhost/lexer.ae`) must produce the
//! same token stream as the Rust reference (`ae_syntax::token_dump`, exposed
//! as `ae emit-tokens`). This pins representative sources in-process through
//! the interpreter; the full 590-file corpus sweep on every backend lives in
//! `scripts/lexer_parity.py` (CI runs the legacy and pure sweeps).

use ae_compiler::frontend::{interpret_path_with_args, PackageImports};
use ae_compiler::token_dump;
use std::path::{Path, PathBuf};

fn repo_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn norm(s: &str) -> String {
    s.replace("\r\n", "\n").trim_end().to_owned()
}

/// Run the AE lexer over `target` through the interpreter and return its dump.
fn ae_lexer_dump(target: &Path) -> String {
    let lexer = repo_path("selfhost/lexer.ae");
    let imports = PackageImports::new();
    let args = vec![lexer.display().to_string(), target.display().to_string()];
    let (out, code) = interpret_path_with_args(&lexer, &imports, &args)
        .unwrap_or_else(|e| panic!("AE lexer failed on {}: {}", target.display(), e.1));
    assert_eq!(code, 0, "AE lexer exited {code} on {}", target.display());
    out
}

fn assert_matches(source: &str, target: &Path) {
    let want = token_dump(source).expect("reference lex");
    let got = ae_lexer_dump(target);
    assert_eq!(
        norm(&want),
        norm(&got),
        "token stream diverged for {}",
        target.display()
    );
}

#[test]
fn selfhost_lexer_matches_the_rust_token_stream() {
    // The interpreter walks the lexer's deeply nested scan expressions, so it
    // needs more stack than the default test thread carries (the CLI runs it
    // on the main thread). Give the worker a generous stack.
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(run)
        .expect("spawn lexer worker")
        .join()
        .expect("lexer worker");
}

fn run() {
    // A synthetic source exercising every token kind: keywords, the full
    // operator set (single, two-character, compound, shifts), integer and
    // float literals (incl. 16-17-digit and exponent forms), char escapes
    // (incl. a non-ASCII scalar and a \u{..} escape), string escapes and
    // non-ASCII text, and a line comment.
    let synthetic = r#"fn main() { let x = 42; var y = 1.5; print("hi"); }
// a line comment
== != <= >= -> && || .. => ::
+ - * / % < > ^ ! . ? # | ( ) { } [ ] , : & ; =
+= -= *= /= %= << >>
0 42 9223372036854775807
0.0 1.5 1e3 1e-15 1e308 0.5403023058681398 1.7976931348623157e308 3.14159 0.0005 4294967295.25 2.5E-2
'a' '\n' '\t' '\'' '\\' '\0' '中' '\u{1F600}'
"hello" "with\nescape" "中文😀" "quote\"inside" "back\\slash"
let mut if else while return for in break continue assert true false use struct enum match trait impl unsafe const as extern
"#;
    let dir = std::env::temp_dir().join(format!("ae_selfhost_lexer_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let synthetic_path = dir.join("synthetic.ae");
    std::fs::write(&synthetic_path, synthetic).expect("write synthetic");
    assert_matches(synthetic, &synthetic_path);

    // Real corpus fixtures spanning strings, chars, floats, operators,
    // structs, comments and non-ASCII text.
    for rel in [
        "examples/hello.ae",
        "examples/sum_numbers.ae",
        "tests/run/parse_float.ae",
        "tests/run/parse_f64.ae",
        "tests/run/f32_char_unit_ptr_usize.ae",
        "tests/run/regex_helpers.ae",
        "tests/run/compound_call_string.ae",
        "tests/run/place_borrow_arguments.ae",
        "tests/run/string_map.ae",
        "tests/run/json_helpers.ae",
        "tests/run/ini_config.ae",
        "tests/run/nested_vectors.ae",
    ] {
        let path = repo_path(rel);
        let source = std::fs::read_to_string(&path).expect("read fixture");
        assert_matches(&source, &path);
    }
    let _ = std::fs::remove_dir_all(&dir);
}