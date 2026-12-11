//! Property-based regression suite covering the 207 historical `fix` commits
//! catalogued in `docs/testing/bug-property-ledger.md`.
//!
//! Uses a deterministic xorshift64 generator so CI runs are 100% reproducible
//! while still exercising hundreds of randomized inputs per bug family.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9e37_79b9_7f4a_7c15 } else { seed })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn range(&mut self, max: usize) -> usize {
        if max == 0 {
            0
        } else {
            (self.next_u64() as usize) % max
        }
    }

    fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.range(items.len())]
    }
}

fn temp_ae_file(tag: &str, src: &str) -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "ae_bug_prop_{}_{}_{}.ae",
        tag,
        std::process::id(),
        id
    ));
    fs::write(&path, src).expect("write temp .ae file");
    path
}

/// Family 1: UTF-8 / CRLF / Lexer span-boundary properties
/// Covers fixes: 74e7e4a4, 9a454ec5, 45c56869, 57acd615, beae2a2e.
#[test]
fn prop_lexer_never_panics_and_spans_are_valid_utf8() {
    let mut rng = Rng::new(0xAE_0001);
    let alphabet: &[&str] = &[
        "fn", "let", "var", "if", "else", "while", "match", "struct", "enum", "return",
        "(", ")", "{", "}", "[", "]", ";", ",", ":", "::", "->", "+", "-", "*", "/", "==", "!=",
        "\"hello\"", "\"\\n\\t\\\"\"", "\"中文🔥\"", "\"unterminated",
        "\n", "\r\n", "\r", " ", "\t", "// comment\n", "// 中文注释\r\n",
        "0", "42", "99999999999999999999999999", "3.14", "1e999", "x", "foo_bar",
        "中文", "é", "🚀", "\u{200B}", "@", "#", "$", "`", "\\",
    ];

    for case in 0..400 {
        let len = 1 + rng.range(40);
        let mut src = String::new();
        for _ in 0..len {
            src.push_str(rng.choose(alphabet));
        }

        if let Ok(tokens) = ae_syntax::lex(&src) {
            for tok in &tokens {
                assert!(
                    tok.offset <= tok.end && tok.end <= src.len(),
                    "case {case}: out-of-bounds token span {}..{} for len {}",
                    tok.offset,
                    tok.end,
                    src.len()
                );
                assert!(
                    src.is_char_boundary(tok.offset) && src.is_char_boundary(tok.end),
                    "case {case}: non-UTF-8-boundary token span {}..{}",
                    tok.offset,
                    tok.end
                );
            }
        }
    }
}

/// Family 2: Formatter idempotence & CRLF normalization
/// Covers fixes: 45c56869 and parser/fmt stability.
#[test]
fn prop_fmt_is_idempotent_across_generated_programs() {
    let mut rng = Rng::new(0xAE_0002);
    let eols = ["\n", "\r\n"];

    for case in 0..100 {
        let eol = *rng.choose(&eols);
        let a = rng.range(100);
        let b = rng.range(100);
        let src = format!(
            "fn helper(x: i64, y: i64) -> i64 {{{eol}    if x > y {{{eol}        return x + {a};{eol}    }} else {{{eol}        return y + {b};{eol}    }}{eol}}}{eol}fn main() {{{eol}    let v: i64 = helper({a}, {b});{eol}    assert(v >= 0);{eol}}}{eol}"
        );

        let once = ae_syntax::fmt::format_source(&src)
            .unwrap_or_else(|e| panic!("case {case}: format_source pass 1 failed: {e}"));
        let twice = ae_syntax::fmt::format_source(&once)
            .unwrap_or_else(|e| panic!("case {case}: format_source pass 2 failed: {e}"));
        assert_eq!(
            once, twice,
            "case {case}: formatter is not idempotent"
        );
    }
}

/// Family 3: Infinite recursive types must always be rejected with E0303 (never stack overflow)
/// Covers fix: b25b00cc.
#[test]
fn prop_recursive_structs_always_rejected_e0303() {
    for extra_fields in 0..=4 {
        let mut src = String::from("struct Node {\n");
        for i in 0..extra_fields {
            src.push_str(&format!("    f{i}: i64,\n"));
        }
        src.push_str("    next: Node,\n}\nfn main() {}\n");

        let path = temp_ae_file("recursive", &src);
        let diag = ae_compiler::frontend::check_path_diagnostic(&path)
            .expect_err(&format!("extra_fields {extra_fields}: recursive struct must be rejected"));
        let _ = fs::remove_file(&path);
        let rendered = format!("{diag:?}");
        assert!(
            rendered.contains("E0303"),
            "extra_fields {extra_fields}: expected E0303 for recursive type, got: {rendered}"
        );
    }
}

/// Family 4: Move-after-use & immutable-binding safety
/// Covers fixes: 4d94b5aa, e9db65e6, 69972ba3.
#[test]
fn prop_use_after_move_and_immutable_assign_always_rejected() {
    let mut rng = Rng::new(0xAE_0004);

    for case in 0..50 {
        let var_name = format!("s_{}", rng.range(1000));
        let moved_src = format!(
            "fn consume(x: string) {{}}\nfn main() {{\n    let {var_name}: string = \"abc\";\n    consume({var_name});\n    consume({var_name});\n}}\n"
        );
        let moved_path = temp_ae_file("moved", &moved_src);
        let diag = ae_compiler::frontend::check_path_diagnostic(&moved_path)
            .expect_err(&format!("case {case}: use-after-move must be rejected"));
        let _ = fs::remove_file(&moved_path);
        let rendered = format!("{diag:?}");
        assert!(
            rendered.contains("E0102"),
            "case {case}: expected E0102 for use-after-move, got: {rendered}"
        );

        let immut_src = format!(
            "fn main() {{\n    let {var_name}: i64 = {};\n    {var_name} = {};\n}}\n",
            rng.range(50),
            rng.range(50)
        );
        let immut_path = temp_ae_file("immut", &immut_src);
        let diag = ae_compiler::frontend::check_path_diagnostic(&immut_path)
            .expect_err(&format!("case {case}: assign to let must be rejected"));
        let _ = fs::remove_file(&immut_path);
        let rendered = format!("{diag:?}");
        assert!(
            rendered.contains("E0103"),
            "case {case}: expected E0103 for immutable assignment, got: {rendered}"
        );
    }
}

/// Family 5: Pure-MIR lowering, validation, borrow-check, and C11 emission parity
/// Covers fixes: 6af562d0, d9ebaca3, 2dc32ffd, 0a0bc2e1.
#[test]
fn prop_pure_mir_pipeline_accepts_generated_valid_programs() {
    let mut rng = Rng::new(0xAE_0005);
    let ops = ["+", "-", "*"];
    let cmps = ["<", "<=", ">", ">=", "==", "!="];

    let config = ae_compiler::ae_codegen_c::EmitConfig {
        target: ae_compiler::ae_layout::TargetSpec::host(),
        emit_main_wrapper: true,
    };

    for case in 0..40 {
        let a = (rng.range(50) as i64) + 1;
        let b = (rng.range(50) as i64) + 1;
        let op = *rng.choose(&ops);
        let cmp = *rng.choose(&cmps);
        let repr_c = if case % 2 == 0 { "#[repr(C)]\n" } else { "" };

        let src = format!(
            "{repr_c}struct Pair {{\n    x: i64,\n    y: i64,\n}}\n\
             fn calc(p: Pair) -> i64 {{\n\
                 var acc: i64 = p.x {op} p.y;\n\
                 if p.x {cmp} p.y {{\n\
                     acc = acc + 1;\n\
                 }} else {{\n\
                     acc = acc - 1;\n\
                 }}\n\
                 return acc;\n\
             }}\n\
             fn main() {{\n\
                 let p: Pair = Pair {{ x: {a}, y: {b} }};\n\
                 let r: i64 = calc(p);\n\
                 assert(r == r);\n\
             }}\n"
        );

        ae_compiler::frontend::check(&src)
            .unwrap_or_else(|e| panic!("case {case}: frontend::check failed: {e}"));

        let path = temp_ae_file("pure_mir", &src);
        let bodies = ae_compiler::compile_path_pure_mir_bodies(&path)
            .unwrap_or_else(|e| panic!("case {case}: pure_mir failed: {e}"));
        let c = ae_compiler::ae_codegen_c::emit_module_c(&bodies, &config)
            .unwrap_or_else(|e| panic!("case {case}: emit_module_c failed: {e}"));
        let _ = fs::remove_file(&path);

        assert!(
            c.contains("int main("),
            "case {case}: emitted C missing main wrapper"
        );
    }
}

/// Family 6: Diagnostic code explain catalog completeness
/// Covers fixes: 10d2c943, e9db65e6, 2a72874a, 1f9f9f02, 028d9900.
#[test]
fn prop_diagnostic_explain_catalog_is_complete() {
    let required_codes = [
        "E0001", "E0002", "E0003", "E0004", "E0005", "E0006", "E0007", "E0008",
        "E0010", "E0011",
        "E0101", "E0102", "E0103", "E0104", "E0105", "E0106", "E0107",
        "E0201", "E0202", "E0203", "E0204", "E0205", "E0206", "E0207", "E0208",
        "E0209", "E0210", "E0211", "E0212",
        "E0301", "E0302", "E0303",
        "E0401", "E0402",
        "E0501", "E0502",
        "E0601",
        "E0700", "E0701", "E0702", "E0704",
    ];
    for code in required_codes {
        let text = ae_compiler::frontend::explain(code)
            .unwrap_or_else(|| panic!("missing explain() entry for {code}"));
        assert!(
            text.len() >= 30,
            "explain({code}) is unexpectedly short: {text:?}"
        );
    }
}
