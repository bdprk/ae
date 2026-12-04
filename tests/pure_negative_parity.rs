//! ADR-0243 stage 2: the pure pipeline must reject every negative fixture the
//! authoritative route rejects, and with the same positioned message. A
//! divergence is either a lowering/checker bug or a diagnostic move, and must
//! be fixed here rather than allowlisted. The accepted fixtures are covered by
//! `pure_borrowck_calibration` (every accepted program lowers, validates and
//! borrow-checks with no skip).
use std::{fs, path::Path, process::Command};

fn first_diagnostic(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr)
        .replace("\r\n", "\n")
        .lines()
        .find(|line| line.starts_with("ae: "))
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn pure_route_rejects_every_negative_with_the_same_message() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = root.join("tests").join("ui");
    let mut cases: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "ae"))
        .collect();
    cases.sort();
    assert!(cases.len() > 100, "expected the ui corpus, found {}", cases.len());

    let ae = env!("CARGO_BIN_EXE_ae");
    let mut negatives = 0usize;
    let mut failures = Vec::new();
    for case in &cases {
        let check = Command::new(ae).arg("check").arg(case).output().unwrap();
        // An accepted fixture (a positive case kept in `tests/ui`) is covered
        // by the calibration gate, not here.
        if check.status.success() {
            continue;
        }
        negatives += 1;
        let pure = Command::new(ae).arg("emit-pure-c").arg(case).output().unwrap();
        let want = first_diagnostic(&check.stderr);
        if pure.status.success() {
            failures.push(format!("{}: the pure route accepted a rejected program", case.display()));
            continue;
        }
        let got = first_diagnostic(&pure.stderr);
        if want != got {
            failures.push(format!(
                "{}: diagnostic mismatch\n--- authoritative\n{want}\n--- pure route\n{got}",
                case.display()
            ));
        }
    }
    assert!(negatives > 100, "expected the negative corpus, found {negatives}");
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}