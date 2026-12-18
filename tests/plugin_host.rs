#![cfg(unix)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn compile_plugin(source: &Path, output: &Path) {
    let compiler = env::var_os("CC").unwrap_or_else(|| "cc".into());
    let built = Command::new(compiler)
        .arg("-shared")
        .arg("-fPIC")
        .arg(source)
        .arg("-o")
        .arg(output)
        .output()
        .expect("compile plugin");
    assert!(
        built.status.success(),
        "plugin compile failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
}

fn run_plugin_host(
    script: &Path,
    plugin: &Path,
    mode: Option<&str>,
    timeout: Option<&str>,
    backend: Option<&str>,
) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ae"));
    command.arg("run");
    if let Some(backend) = backend {
        command.arg(backend);
    }
    command.arg(script).arg("--").arg(plugin);
    if let Some(mode) = mode {
        command.arg(mode);
    }
    if let Some(timeout) = timeout {
        command.env("AE_PLUGIN_TIMEOUT_MS", timeout);
    }
    command.output().expect("run plugin host")
}

fn temp_dir(label: &str) -> PathBuf {
    let path = env::temp_dir().join(format!("ae-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("create temp directory");
    path
}

#[test]
fn native_plugin_worker_handles_calls_crashes_and_timeouts() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let work = temp_dir("plugin-host");
    let echo_so = work.join("libae_echo.so");
    let fault_so = work.join("libae_fault.so");
    compile_plugin(&root.join("tests/plugin/echo_plugin.c"), &echo_so);
    compile_plugin(&root.join("tests/plugin/fault_plugin.c"), &fault_so);

    for backend in [None, Some("--legacy")] {
        let ok = run_plugin_host(
            &root.join("tests/plugin/plugin_host.ae"),
            &echo_so,
            None,
            None,
            backend,
        );
        assert!(
            ok.status.success(),
            "plugin host failed ({backend:?}): {}",
            String::from_utf8_lossy(&ok.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&ok.stdout), "echo:hello\necho:pi\n");

        let crash = run_plugin_host(
            &root.join("tests/plugin/fault_host.ae"),
            &fault_so,
            Some("crash"),
            None,
            backend,
        );
        assert!(!crash.status.success(), "crash was not isolated ({backend:?})");
        assert!(
            String::from_utf8_lossy(&crash.stderr)
                .contains("plugin_call: the isolated worker terminated or timed out"),
            "missing crash diagnostic ({backend:?}): {}",
            String::from_utf8_lossy(&crash.stderr)
        );

        let timeout = run_plugin_host(
            &root.join("tests/plugin/fault_host.ae"),
            &fault_so,
            Some("hang"),
            Some("100"),
            backend,
        );
        assert!(!timeout.status.success(), "timeout was not isolated ({backend:?})");
        assert!(
            String::from_utf8_lossy(&timeout.stderr)
                .contains("plugin_call: the isolated worker terminated or timed out"),
            "missing timeout diagnostic ({backend:?}): {}",
            String::from_utf8_lossy(&timeout.stderr)
        );
    }

    let _ = fs::remove_dir_all(work);
}
