use std::{fs, process::Command};

#[test]
fn thir_is_deterministic_and_rejects_invalid_programs() {
    let dir = std::env::temp_dir().join(format!("ae-thir-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test.ae");
    let emit = || {
        Command::new(env!("CARGO_BIN_EXE_ae"))
            .arg("emit-thir")
            .arg(&path)
            .output()
            .unwrap()
    };
    fs::write(
        &path,
        "fn main() { assert(twice(2) == 4); } fn twice(x: i64) -> i64 {return x+x;}",
    )
    .unwrap();
    let output = emit();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, emit().stdout);
    let dump = String::from_utf8(output.stdout).unwrap();
    for fact in ["ThirBody", "Global", "Binary", "Assert", "Int(I64)"] {
        assert!(dump.contains(fact), "{fact} missing from {dump}");
    }
    fs::write(&path, "fn wrong() -> i64 { if true { return 1; } }").unwrap();
    let error = emit();
    assert!(!error.status.success());
    assert!(
        String::from_utf8_lossy(&error.stderr)
            .contains("function may exit without returning a value"),
        "{error:?}"
    );
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn imported_bodies_keep_their_scope_and_source_locations() {
    let dir = std::env::temp_dir().join(format!("ae-thir-imports-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let root = dir.join("main.ae");
    let leaf = dir.join("leaf.ae");
    fs::write(
        &leaf,
        "struct Hidden { value: i64 } fn secret() -> i64 { return 7; }
         pub fn exposed() -> i64 { return secret(); }",
    )
    .unwrap();
    fs::write(
        dir.join("bridge.ae"),
        r#"use "leaf.ae";
        pub fn wrap() -> i64 { return exposed(); }"#,
    )
    .unwrap();
    let emit = |body| {
        fs::write(&root, format!("use \"bridge.ae\"; {body}")).unwrap();
        Command::new(env!("CARGO_BIN_EXE_ae"))
            .arg("emit-thir")
            .arg(&root)
            .output()
            .unwrap()
    };
    let good = "fn main() { assert(wrap() == 7); }";
    let output = emit(good);
    assert!(output.status.success(), "{output:?}");
    let dump = String::from_utf8(output.stdout).unwrap();
    assert_eq!(dump.matches("ThirBody {").count(), 4, "{dump}");
    assert!(dump.contains("leaf.ae") && dump.contains("bridge.ae"));
    for source in [
        "fn main() { assert(secret() == 7); }",
        "fn read(x: Hidden) -> i64 { return x.value; }",
        "fn main() { let h = Hidden { value: 1 }; }",
    ] {
        let output = emit(source);
        assert!(!output.status.success(), "{source}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("unknown"),
            "{output:?}"
        );
    }
    fs::write(&leaf, "pub fn exposed() -> i64 { return true; }").unwrap();
    let error = emit(good);
    assert!(!error.status.success());
    assert!(
        String::from_utf8_lossy(&error.stderr).contains("leaf.ae"),
        "{error:?}"
    );
    fs::write(&leaf, "pub fn exposed() -> i64 { return 7; }").unwrap();
    fs::write(
        dir.join("other.ae"),
        "pub fn exposed() -> i64 { return 9; }",
    )
    .unwrap();
    let conflict = emit(r#"use "other.ae"; fn main() {}"#);
    assert!(!conflict.status.success());
    let message = String::from_utf8_lossy(&conflict.stderr);
    assert!(
        message.contains("exposed") && message.contains("imported"),
        "{message}"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn imported_enum_patterns_are_checked_before_mir() {
    let dir = std::env::temp_dir().join(format!("ae-thir-patterns-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let root = dir.join("main.ae");
    fs::write(dir.join("data.ae"), "pub enum Data[T] { Some(T), Empty }").unwrap();
    let emit = |arms: &str| {
        fs::write(
            &root,
            format!(r#"use "data.ae"; fn read(d: Data[i64]) -> i64 {{ match d {{ {arms} }} }}"#),
        )
        .unwrap();
        Command::new(env!("CARGO_BIN_EXE_ae"))
            .arg("emit-thir")
            .arg(&root)
            .output()
            .unwrap()
    };
    let good = emit("Data::Some(n) => {return n;} Data::Empty => {return 0;}");
    assert!(
        good.status.success(),
        "{}",
        String::from_utf8_lossy(&good.stderr)
    );
    let dump = String::from_utf8(good.stdout).unwrap();
    assert!(dump.contains("ThirArm") && dump.contains("Bind("), "{dump}");
    let bad = emit("Data::Some(n) => {return n;}");
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("not exhaustive"),
        "{bad:?}"
    );
    fs::remove_dir_all(dir).unwrap();
}
