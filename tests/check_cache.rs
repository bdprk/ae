use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("ae-check-{}-{nonce}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn write(&self, name: &str, source: &str) {
        fs::write(self.0.join(name), source).unwrap();
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ae"));
        cmd.current_dir(&self.0)
            .env("AE_CACHE", self.0.join("cache"))
            .env("AE_TIMINGS", "1")
            .env_remove("AE_CACHE_LIMIT")
            .env_remove("AE_QUERY_VERIFY");
        cmd
    }

    fn check(&self, ok: bool) -> String {
        let out = self.command().args(["check", "main.ae"]).output().unwrap();
        assert_eq!(out.status.success(), ok, "{out:?}");
        String::from_utf8(out.stderr).unwrap()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn check_validates_transitive_sources_even_if_their_interface_is_unchanged() {
    let ws = Workspace::new();
    ws.write(
        "main.ae",
        "use \"middle.ae\"; fn main() { print(middle()); }",
    );
    ws.write(
        "middle.ae",
        "use \"leaf.ae\"; pub fn middle() -> i64 { return leaf(); }",
    );
    ws.write("leaf.ae", "pub fn leaf() -> i64 { return 1; }");
    assert!(ws.check(true).contains("miss interfaces_reused=0"));
    assert!(ws.check(true).contains("hit interfaces_reused=3"));
    ws.write("leaf.ae", "pub fn leaf() -> i64 { return 2; }");
    assert!(ws.check(true).contains("miss interfaces_reused=2"));
    ws.write("leaf.ae", "pub fn leaf() -> i64 { return false; }");
    assert!(!ws.check(false).contains("check-cache: hit"));
    ws.write("leaf.ae", "pub fn leaf() -> bool { return true; }");
    ws.check(false);
    fs::remove_file(ws.0.join("leaf.ae")).unwrap();
    ws.check(false);
}

#[test]
fn corrupt_snapshot_and_cache_clear_force_fresh_checks() {
    let ws = Workspace::new();
    ws.write("main.ae", "fn main() { print(12345); }");
    ws.check(true);
    let stats = ws.command().args(["cache", "stats"]).output().unwrap();
    assert!(
        String::from_utf8(stats.stdout)
            .unwrap()
            .contains("check entries: 1")
    );
    let entry = fs::read_dir(ws.0.join("cache/frontend"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("check");
    assert!(!fs::read_to_string(&entry).unwrap().contains("print("));
    fs::write(entry, "partial").unwrap();
    assert!(ws.check(true).contains("check-cache: miss"));
    assert!(ws.check(true).contains("check-cache: hit"));
    assert!(
        ws.command()
            .args(["cache", "clear"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(ws.check(true).contains("check-cache: miss"));
}

#[test]
fn repeated_checks_preserve_warnings_and_explicit_verification() {
    let ws = Workspace::new();
    ws.write("main.ae", "fn main() { unsafe { print(1); } }");
    for _ in 0..2 {
        assert!(ws.check(true).contains("W0702"));
    }
    ws.write("main.ae", "fn main() {}");
    ws.check(true);
    let out = ws
        .command()
        .env("AE_QUERY_VERIFY", "1")
        .args(["check", "main.ae"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        !String::from_utf8(out.stderr)
            .unwrap()
            .contains("check-cache: hit")
    );
}

#[test]
fn package_policies_are_shared_by_resolver_and_checker() {
    let ws = Workspace::new();
    fs::create_dir(ws.0.join("src")).unwrap();
    ws.write(
        "ae.toml",
        "[package]\nname='app'\nversion='0.1.0'\nedition='2026'\nae='0.1'\n[unsafe]\nforbid=true\n",
    );
    for (source, expected) in [
        ("use std::core::text; fn main() {}", "expected"),
        (
            "fn main() { unsafe { print(1); } }",
            "unsafe code is forbidden",
        ),
        (
            "use \"@unknown\"; fn main() {}",
            "unknown package dependency",
        ),
    ] {
        ws.write("src/main.ae", source);
        for command in ["check", "emit-resolve", "emit-hir", "emit-types"] {
            let out = ws.command().args([command, "."]).output().unwrap();
            let error = String::from_utf8_lossy(&out.stderr);
            assert!(
                !out.status.success() && error.contains(expected),
                "{command}: {error}"
            );
        }
    }
}
