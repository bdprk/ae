use std::{fs, path::Path, process::Command};

fn query(path: &Path) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_ae"))
        .args(["cache", "query"])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn std_interfaces_follow_the_compiler_search_path() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let report = query(&root.join("tests/run/mcp_client.ae"));
    assert!(
        report.contains("imports: 4") && report.contains("imported interfaces: 4"),
        "{report}"
    );
}

#[test]
fn package_alias_and_relative_path_share_one_interface() {
    let dir = std::env::temp_dir().join(format!(
        "ae-query-package-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    for (name, extra) in [
        ("app", "[dependencies]\nmodel={path='../model'}"),
        ("model", ""),
    ] {
        let path = dir.join(name);
        fs::create_dir_all(path.join("src")).unwrap();
        fs::write(
            path.join("ae.toml"),
            format!(
                "[package]\nname='{name}'\nversion='0.1.0'\nedition='2026'\nae='0.1'\n{extra}\n"
            ),
        )
        .unwrap();
    }
    let app = dir.join("app");
    let lib = dir.join("model/src/lib.ae");
    fs::write(
        app.join("src/main.ae"),
        r#"use "@model";
use "../../model/src/lib.ae";
fn read(x: Model) -> i64 { return x.key; }
fn main() {}"#,
    )
    .unwrap();
    fs::write(
        &lib,
        "pub struct Model { key: i64 } fn private() -> i64 { return 1; }",
    )
    .unwrap();
    for command in ["emit-resolve", "emit-types", "emit-hir", "emit-thir"] {
        let out = Command::new(env!("CARGO_BIN_EXE_ae"))
            .arg(command)
            .arg(&app)
            .output()
            .unwrap();
        assert!(out.status.success(), "{command}: {out:?}");
        assert!(!out.stdout.is_empty());
    }
    let first = query(&app);
    assert!(
        first.contains("imported interfaces: 1") && first.contains("read -> [1]"),
        "{first}"
    );
    fs::write(
        &lib,
        "pub struct Model { key: i64 } fn private() -> i64 { return 2; }",
    )
    .unwrap();
    assert_eq!(first, query(&app));
    fs::write(&lib, "pub struct Model { key: bool }").unwrap();
    let changed = query(&app);
    let fingerprint = |s: &str| {
        s.lines()
            .find(|l| l.starts_with("check fingerprint:"))
            .unwrap()
            .to_owned()
    };
    assert_ne!(fingerprint(&first), fingerprint(&changed));
    assert!(!app.join("ae.lock").exists());
    fs::remove_dir_all(dir).unwrap();
}
