//! Shared discovery for the CLI compatibility gate and differential test seeds.

use std::{fs, path::PathBuf};

pub fn edition_2026() -> Vec<(String, PathBuf, PathBuf)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/editions/2026");
    let mut cases = Vec::new();
    for entry in fs::read_dir(root).expect("read Edition 2026 corpus") {
        let entry = entry.expect("read corpus entry");
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let name = entry.file_name().into_string().expect("UTF-8 corpus name");
        let mut sources = [dir.join("src/main.ae"), dir.join("main.ae")]
            .into_iter()
            .filter(|path| path.is_file());
        let src = sources
            .next()
            .unwrap_or_else(|| panic!("{name}: missing main.ae"));
        assert!(sources.next().is_none(), "{name}: ambiguous entry point");
        assert!(
            dir.join("expected.stdout").is_file(),
            "{name}: missing expected.stdout"
        );
        cases.push((name, src, dir.join("expected.stdout")));
    }
    cases.sort_by(|a, b| a.0.cmp(&b.0));
    for required in [
        "arrays",
        "base64_demo",
        "basic_pkg",
        "closures",
        "csv_analytics",
        "enums",
        "find_text",
    ] {
        assert!(
            cases.iter().any(|(name, ..)| name == required),
            "missing frozen case {required}"
        );
    }
    cases
}
