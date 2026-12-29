use std::{fs, process::Command};

#[test]
fn audit_checks_transitive_and_optional_dev_requests_offline() {
    let dir = std::env::temp_dir().join(format!(
        "ae-audit-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    for (name, config) in [
        ("app","[authority]\nnet=true\nwrite=false\n[dependencies]\nmid={path='../mid'}\n[dev-dependencies]\nhelper={path='../helper'}"),
        ("mid","[dependencies]\nleaf={path='../leaf'}"),
        ("leaf","[unsafe]\nforbid=true\n[authority]\nnet=true\nwrite=false"),
        ("helper","[authority]\nwrite=true\nexec=true"),
    ] {
        let path=dir.join(name);
        fs::create_dir_all(path.join("src")).unwrap();
        fs::write(path.join("src/main.ae"),"fn main() {}").unwrap();
        fs::write(path.join("ae.toml"),format!("[package]\nname='{name}'\nversion='0.1.0'\nedition='2026'\nae='0.1'\n{config}\n")).unwrap();
    }
    let run = |dev: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ae"));
        cmd.current_dir(dir.join("app"))
            .args(["audit", "--offline"]);
        if dev {
            cmd.arg("--dev");
        }
        cmd.output().unwrap()
    };
    let normal = run(false);
    let dev = run(true);
    assert!(!dir.join("app/ae.lock").exists());
    fs::remove_dir_all(dir).unwrap();
    assert!(normal.status.success(), "{normal:?}");
    let report = String::from_utf8(normal.stdout).unwrap();
    assert!(
        report.contains("leaf 0.1.0 unsafe.forbid=true")
            && report.contains("net: allowed")
            && !report.contains("helper"),
        "{report}"
    );
    assert_eq!(dev.status.code(), Some(1), "{dev:?}");
    let report = String::from_utf8(dev.stdout).unwrap();
    assert!(
        report.contains("write: denied")
            && report.contains("exec: not granted")
            && report.contains("violations: 2"),
        "{report}"
    );
}
