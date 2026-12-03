use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    fn new(label: &str) -> Self {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("ae_pkg_mvs_{label}_{}_{id}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }

    fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }

    fn run_ae(&self, cwd: &Path, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_ae"))
            .current_dir(cwd)
            .env("AE_CACHE", self.cache_dir())
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_package(dir: &Path, manifest: &str, lib_or_main: (&str, &str)) {
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("ae.toml"), manifest).unwrap();
    fs::write(dir.join("src").join(lib_or_main.0), lib_or_main.1).unwrap();
}

fn publish_to_registry(ws: &TempWorkspace, pkg_dir: &Path, registry_dir: &Path) {
    let out = ws.run_ae(
        ws.path(),
        &[
            "publish",
            pkg_dir.to_str().unwrap(),
            "--registry",
            registry_dir.to_str().unwrap(),
        ],
    );
    assert!(
        out.status.success(),
        "ae publish failed for {}: {}",
        pkg_dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn diamond_mvs_selects_minimum_satisfying_version_and_locks_it() {
    let ws = TempWorkspace::new("diamond");
    let registry = ws.path().join("registry");

    // Publish common 1.0.0, 1.2.0, and 1.5.0 with distinct runtime return values.
    for (version, tag) in [("1.0.0", 100), ("1.2.0", 120), ("1.5.0", 150)] {
        let common_dir = ws.path().join(format!("common_{version}"));
        write_package(
            &common_dir,
            &format!("[package]\nname = \"common\"\nversion = \"{version}\"\nedition = \"2026\"\nae = \"0.1\"\n"),
            ("lib.ae", &format!("pub fn common_tag() -> i64 {{ return {tag}; }}\n")),
        );
        publish_to_registry(&ws, &common_dir, &registry);
    }

    // Publish `a` requiring common >= 1.0.0, and `b` requiring common >= 1.2.0.
    let a_dir = ws.path().join("pkg_a");
    write_package(
        &a_dir,
        "[package]\nname = \"a\"\nversion = \"1.0.0\"\nedition = \"2026\"\nae = \"0.1\"\n\n[dependencies]\ncommon = { registry = \"../registry\", version = \">=1.0.0\" }\n",
        ("lib.ae", "use \"@common\";\npub fn from_a() -> i64 { return common_tag(); }\n"),
    );
    publish_to_registry(&ws, &a_dir, &registry);

    let b_dir = ws.path().join("pkg_b");
    write_package(
        &b_dir,
        "[package]\nname = \"b\"\nversion = \"1.0.0\"\nedition = \"2026\"\nae = \"0.1\"\n\n[dependencies]\ncommon = { registry = \"../registry\", version = \">=1.2.0\" }\n",
        ("lib.ae", "use \"@common\";\npub fn from_b() -> i64 { return common_tag(); }\n"),
    );
    publish_to_registry(&ws, &b_dir, &registry);

    // Root depends on both `a` and `b`.
    let app_dir = ws.path().join("app");
    write_package(
        &app_dir,
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nae = \"0.1\"\n\n[dependencies]\na = { registry = \"../registry\", version = \"^1.0.0\" }\nb = { registry = \"../registry\", version = \"^1.0.0\" }\n",
        ("main.ae", "use \"@a\";\nuse \"@b\";\nfn main() {\n    print(from_a());\n    print(from_b());\n}\n"),
    );

    let update = ws.run_ae(&app_dir, &["update"]);
    assert!(
        update.status.success(),
        "ae update failed: {}",
        String::from_utf8_lossy(&update.stderr)
    );

    let lock = fs::read_to_string(app_dir.join("ae.lock")).unwrap();
    assert!(lock.starts_with("ae-lock-v1\n"), "unexpected lock header:\n{lock}");
    assert!(lock.contains("archive common 1.2.0 "), "MVS should lock common 1.2.0:\n{lock}");
    assert!(!lock.contains("archive common 1.5.0 "), "MVS must NOT select 1.5.0:\n{lock}");
    assert!(!lock.contains("archive common 1.0.0 "), "MVS must NOT select 1.0.0:\n{lock}");

    let exe_path = app_dir.join(if cfg!(windows) { "app.exe" } else { "app" });
    let build = ws.run_ae(&app_dir, &["build", "--offline", "-o", exe_path.to_str().unwrap()]);
    assert!(
        build.status.success(),
        "ae build --offline failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let ran = Command::new(&exe_path).output().unwrap();
    assert!(ran.status.success());
    assert_eq!(String::from_utf8_lossy(&ran.stdout).replace("\r\n", "\n"), "120\n120\n");
}

#[test]
fn unsatisfiable_diamond_constraints_report_clear_diagnostic() {
    let ws = TempWorkspace::new("unsatisfiable");
    let registry = ws.path().join("registry");

    for version in ["1.0.0", "1.2.0", "1.5.0"] {
        let common_dir = ws.path().join(format!("common_{version}"));
        write_package(
            &common_dir,
            &format!("[package]\nname = \"common\"\nversion = \"{version}\"\nedition = \"2026\"\nae = \"0.1\"\n"),
            ("lib.ae", "pub fn common_tag() -> i64 { return 1; }\n"),
        );
        publish_to_registry(&ws, &common_dir, &registry);
    }

    let a_dir = ws.path().join("pkg_a");
    write_package(
        &a_dir,
        "[package]\nname = \"a\"\nversion = \"1.0.0\"\nedition = \"2026\"\nae = \"0.1\"\n\n[dependencies]\ncommon = { registry = \"../registry\", version = \">=1.5.0\" }\n",
        ("lib.ae", "use \"@common\";\npub fn from_a() -> i64 { return common_tag(); }\n"),
    );
    publish_to_registry(&ws, &a_dir, &registry);

    let b_dir = ws.path().join("pkg_b");
    write_package(
        &b_dir,
        "[package]\nname = \"b\"\nversion = \"1.0.0\"\nedition = \"2026\"\nae = \"0.1\"\n\n[dependencies]\ncommon = { registry = \"../registry\", version = \"<1.2.0\" }\n",
        ("lib.ae", "use \"@common\";\npub fn from_b() -> i64 { return common_tag(); }\n"),
    );
    publish_to_registry(&ws, &b_dir, &registry);

    let app_dir = ws.path().join("app");
    write_package(
        &app_dir,
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nae = \"0.1\"\n\n[dependencies]\na = { registry = \"../registry\", version = \"^1.0.0\" }\nb = { registry = \"../registry\", version = \"^1.0.0\" }\n",
        ("main.ae", "use \"@a\";\nuse \"@b\";\nfn main() {\n    print(from_a() + from_b());\n}\n"),
    );

    let update = ws.run_ae(&app_dir, &["update"]);
    assert!(!update.status.success(), "unsatisfiable diamond must fail");
    let stderr = String::from_utf8_lossy(&update.stderr);
    assert!(stderr.contains("common"), "diagnostic must name conflicting package 'common': {stderr}");
    assert!(stderr.contains(">=1.5.0"), "diagnostic must name >=1.5.0 constraint: {stderr}");
    assert!(stderr.contains("<1.2.0"), "diagnostic must name <1.2.0 constraint: {stderr}");
    assert!(
        stderr.contains("1.0.0") && stderr.contains("1.2.0") && stderr.contains("1.5.0"),
        "diagnostic must list candidate versions considered: {stderr}"
    );
}

#[test]
fn publish_consume_offline_build_and_vendor_round_trip() {
    let ws = TempWorkspace::new("roundtrip");
    let registry = ws.path().join("registry");

    // Publish two versions so we also verify MVS + sorted vendor selection.
    for (version, value) in [("1.2.0", 42), ("1.10.0", 999)] {
        let lib_dir = ws.path().join(format!("greeter_{version}"));
        write_package(
            &lib_dir,
            &format!("[package]\nname = \"greeter\"\nversion = \"{version}\"\nedition = \"2026\"\nae = \"0.1\"\n"),
            ("lib.ae", &format!("pub fn greet_code() -> i64 {{ return {value}; }}\n")),
        );
        publish_to_registry(&ws, &lib_dir, &registry);
    }

    assert!(registry.join("greeter-1.2.0.aepkg").is_file());
    assert!(registry.join("greeter-1.10.0.aepkg").is_file());
    let index = fs::read_to_string(registry.join("greeter.index")).unwrap();
    assert!(index.contains("1.2.0 "), "missing 1.2.0 in index:\n{index}");
    assert!(index.contains("1.10.0 "), "missing 1.10.0 in index:\n{index}");

    let app_dir = ws.path().join("app");
    write_package(
        &app_dir,
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nae = \"0.1\"\n\n[dependencies]\ngreeter = { registry = \"../registry\", version = \">=1.2.0\" }\n",
        ("main.ae", "use \"@greeter\";\nfn main() {\n    print(greet_code());\n}\n"),
    );

    let update = ws.run_ae(&app_dir, &["update"]);
    assert!(
        update.status.success(),
        "ae update failed: {}",
        String::from_utf8_lossy(&update.stderr)
    );

    let exe_path = app_dir.join(if cfg!(windows) { "app.exe" } else { "app" });
    let build = ws.run_ae(&app_dir, &["build", "--offline", "-o", exe_path.to_str().unwrap()]);
    assert!(
        build.status.success(),
        "ae build --offline failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let ran = Command::new(&exe_path).output().unwrap();
    assert!(ran.status.success());
    assert_eq!(String::from_utf8_lossy(&ran.stdout).replace("\r\n", "\n"), "42\n");

    let vendor_dir = ws.path().join("vendor");
    let vendor = ws.run_ae(&app_dir, &["vendor", "--dir", vendor_dir.to_str().unwrap()]);
    assert!(
        vendor.status.success(),
        "ae vendor failed: {}",
        String::from_utf8_lossy(&vendor.stderr)
    );
    assert!(
        vendor_dir.join("greeter-1.2.0.aepkg").is_file(),
        "ae vendor must copy MVS-selected greeter-1.2.0.aepkg"
    );
    assert!(
        !vendor_dir.join("greeter-1.10.0.aepkg").exists(),
        "ae vendor must not copy unselected greeter-1.10.0.aepkg"
    );
}

#[test]
fn manifest_ignores_unknown_package_keys_and_top_level_tables_but_rejects_unknown_dep_keys() {
    let ws = TempWorkspace::new("forward_compat");
    let app_dir = ws.path().join("app");
    write_package(
        &app_dir,
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nae = \"0.1\"\nauthors = [\"Test\"]\ndescription = \"Forward-compatible manifest\"\nfuture_flag = true\n\n[metadata]\ntool = \"custom\"\n\n[workspace]\nmembers = []\n",
        ("main.ae", "fn main() {\n    print(7);\n}\n"),
    );

    let check = ws.run_ae(&app_dir, &["check"]);
    assert!(
        check.status.success(),
        "manifest with unknown [package] keys and top-level tables must be accepted: {}",
        String::from_utf8_lossy(&check.stderr)
    );

    // Unknown keys inside a dependency table are still rejected with a clear diagnostic.
    fs::write(
        app_dir.join("ae.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\nae = \"0.1\"\n\n[dependencies]\nhelper = { path = \"../helper\", unknown_dep_key = true }\n",
    )
    .unwrap();
    let bad = ws.run_ae(&app_dir, &["check"]);
    assert!(!bad.status.success(), "unknown dependency key must be rejected");
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(
        stderr.contains("helper") && stderr.contains("unknown_dep_key"),
        "expected dependency and key name in error: {stderr}"
    );
}
