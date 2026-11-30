//! M5.2.04: compile the same edge-case corpus at multiple optimization levels.
//!
//! `ae run` uses GCC -O0; `ae run --release` uses -O2 on the SAME generated C
//! translation unit (src/main.rs). The observable behavior — exit status,
//! stdout, and the positioned stderr line of a trap — must not change with the
//! optimization level (Charter Hard Rule 7: development and release semantics
//! identical). This is a corpus-level check, not the single-program check in
//! `build_is_optimized_by_default_and_debug_builds_behave_the_same`.

use std::path::{Path, PathBuf};
use std::process::Command;

// Fixtures chosen to cover checked arithmetic, overflow traps, strings,
// vectors/maps, enums/match, generics, and the newer std helpers. None needs
// program arguments or OS/network resources.
const FIXTURES: &[&str] = &[
    "int_checked_wrapping_saturating.ae",
    "vector_out_of_bounds.ae", // trap: bounds check
    "match_value_subject.ae",
    "generic_return_annotation.ae",
    "regex_helpers.ae",
    "rand_helpers.ae",
    "bitwise_ops.ae",
    "path_normalize.ae",
    "parse_float.ae",
    "json_helpers.ae",
    "csv_helpers.ae",
    "option_prelude.ae",
    "nested_vectors.ae",
    "string_utils.ae",
];

fn run(path: &Path, release: bool) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ae"));
    command.arg("run").arg(path);
    if release {
        command.arg("--release");
    }
    command.output().expect("invoke ae run")
}

#[test]
fn edge_case_corpus_output_is_identical_at_o0_and_o2() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut compared = 0usize;
    for name in FIXTURES {
        let path = root.join("tests").join("run").join(name);
        let debug = run(&path, false);
        let release = run(&path, true);
        assert_eq!(
            debug.status.code(),
            release.status.code(),
            "{name}: exit status differs between -O0 and -O2"
        );
        assert_eq!(
            String::from_utf8_lossy(&debug.stdout).replace("\r\n", "\n"),
            String::from_utf8_lossy(&release.stdout).replace("\r\n", "\n"),
            "{name}: stdout differs between -O0 and -O2"
        );
        assert_eq!(
            String::from_utf8_lossy(&debug.stderr).replace("\r\n", "\n"),
            String::from_utf8_lossy(&release.stderr).replace("\r\n", "\n"),
            "{name}: stderr (including trap position) differs between -O0 and -O2"
        );
        compared += 1;
    }
    assert!(compared >= 14, "expected the full edge-case corpus");
}
