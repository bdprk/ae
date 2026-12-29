//! Scope-exit ordering across the command-line and owned frontends.
use ae_compiler::{ae_mir, compile_owned_source};
use std::{fs, process::Command};

const CONTROL: &str = r#"
fn snapshot() -> i64 {
    var n = 2;
    defer { print(n); }
    defer { n += 3; }
    if n == 2 { defer { print(8); } return n; }
    return 0;
}
fn main() {
    defer { print(99); }
    print(snapshot());
    for i in 0..4 {
        defer { print(i); }
        if i == 0 { continue; }
        if i == 2 { break; }
        print(12);
    }
}
"#;

const PROPAGATION: &str = r#"
fn read(ok: bool) -> Result[i64, string] {
    if ok { return Result::Ok(41); }
    return Result::Err("failed");
}
fn wrap(ok: bool) -> Result[i64, string] {
    let tag = "cleanup";
    defer { print(tag); }
    let x = read(ok)?;
    defer { print(x); }
    return Result::Ok(x+1);
}
fn main() {
    match wrap(false) {
        Result::Ok(_) => { print("wrong"); }
        Result::Err(e) => { print(e); }
    }
    match wrap(true) {
        Result::Ok(v) => { print(v); }
        Result::Err(_) => { print("wrong"); }
    }
}
"#;

fn cli(label: &str, src: &str, expected: &str) {
    let path = std::env::temp_dir().join(format!("ae-defer-{}-{label}.ae", std::process::id()));
    fs::write(&path, src).unwrap();
    for interp in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ae"));
        cmd.arg("run").arg(&path);
        if interp {
            cmd.arg("--interp");
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
            expected
        );
    }
    fs::remove_file(path).unwrap();
}

fn both(label: &str, src: &str, expected: &str) {
    cli(label, src, expected);
    let bodies = compile_owned_source("defer.ae", src, None).unwrap();
    let mut host = ae_mir::BuiltinHost::new(vec![]);
    ae_mir::eval_module_with_host(&bodies, "main", &[], 10000, 64, &mut host).unwrap();
    assert_eq!(host.stdout_text(), expected);
}

#[test]
fn cleanup_snapshots_return_before_writes_and_respects_loop_exits() {
    both("control", CONTROL, "8\n5\n2\n0\n12\n1\n2\n99\n");
}

#[test]
fn propagation_runs_only_registered_actions() {
    both(
        "propagate",
        PROPAGATION,
        "cleanup\nfailed\n41\ncleanup\n42\n",
    );
}

#[test]
fn actions_are_scoped_and_can_register_inner_actions() {
    both(
        "scope",
        r#"fn main() {
        let label = "end";
        defer { print(label); }
        if true {
            defer { defer {print(3);} print(2); }
            print(1);
        }
        if false { defer {print(0);} }
        print(4);
    }"#,
        "1\n2\n3\n4\nend\n",
    );
}

#[test]
fn cleanup_cannot_escape_to_enclosing_loop_or_function() {
    for jump in ["return;", "break;", "continue;"] {
        let src = format!("fn main() {{while true {{defer {{{jump}}} break;}}}}");
        assert!(compile_owned_source("invalid.ae", &src, None).is_err());
        assert!(ae_compiler::frontend::check_source_diagnostic(&src).is_err());
    }
}

#[test]
fn deferred_reads_cannot_use_a_moved_string() {
    let src = r#"fn main() {let a = "abc"; defer {print(a);} let b = a; print(b);}"#;
    assert!(
        ae_compiler::frontend::check_source_diagnostic(src)
            .unwrap_err()
            .to_string()
            .contains("moved")
    );
    assert!(compile_owned_source("invalid.ae", src, None).is_err());
}

#[test]
fn deferred_loop_can_exit_locally_and_defer_stays_contextual() {
    both(
        "local-loop",
        "fn main(){let defer = 7; defer {while true {print(defer); break;}} print(1);}",
        "1\n7\n",
    );
}
