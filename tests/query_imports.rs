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
        report.contains("imports: 3") && report.contains("imported interfaces: 3"),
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

#[test]
fn historical_and_current_std_paths_share_the_same_query_node() {
    let dir = std::env::temp_dir().join(format!("ae-query-redirects-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ae");
    let mut source = String::new();
    for module in ["std/std/json.ae", "std/std/fs.ae", "std/std/http.ae", "std/std/sync/cancel.ae"] {
        source.push_str(&format!("use \"{module}\";\n"));
    }
    fs::write(&file, format!("{source}fn main() {{}}")).unwrap();
    let original = query(&file);
    assert!(original.contains("imports: 4") && original.contains("imported interfaces: 4"), "{original}");
    fs::write(&file, format!("{source}use \"std/os/json.ae\";\nfn main() {{}}")).unwrap();
    let aliased = query(&file);
    assert!(aliased.contains("imports: 5") && aliased.contains("imported interfaces: 4"), "{aliased}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn query_graph_preserves_diamond_edges_and_lazy_interfaces() {
    use ae_compiler::frontend::{PackageImports, query_inputs};
    let dir = std::env::temp_dir().join(format!("ae-query-diamond-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("main.ae");
    fs::write(&entry, r#"use "a.ae"; use "b.ae"; fn main() {}"#).unwrap();
    fs::write(dir.join("a.ae"), r#"use "leaf.ae"; pub fn a() {}"#).unwrap();
    fs::write(dir.join("b.ae"), r#"use "./leaf.ae"; pub fn b() {}"#).unwrap();
    fs::write(dir.join("leaf.ae"), "pub struct Leaf { id: i64 }").unwrap();

    let imports = PackageImports::new();
    let (mut db, main) = query_inputs(&entry, &imports).unwrap();
    let direct = db.check_file(main).unwrap().imported_interfaces;
    assert_eq!(direct.len(), 2);
    assert_eq!(db.stats().parse_executions, 3);
    let a = db.check_file(direct[0].0).unwrap();
    let b = db.check_file(direct[1].0).unwrap();
    assert_eq!(a.imported_interfaces.len(), 1);
    assert_eq!(a.imported_interfaces, b.imported_interfaces);
    assert_eq!(db.stats().parse_executions, 4);
    let leaf = a.imported_interfaces[0].0;
    db.set_source(leaf, dir.join("leaf.ae").display().to_string(), "pub struct Leaf { id: bool }");
    assert_ne!(db.check_file(a.file).unwrap().fingerprint, a.fingerprint);
    assert_ne!(db.check_file(b.file).unwrap().fingerprint, b.fingerprint);
    assert_eq!(db.check_file(main).unwrap().imported_interfaces, direct);

    fs::write(dir.join("leaf.ae"), r#"use "a.ae";"#).unwrap();
    assert!(query_inputs(&entry, &imports).err().unwrap().contains("circular import"));
    fs::remove_dir_all(dir).unwrap();
}
