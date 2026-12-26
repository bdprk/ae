//! Pure-MIR interpreter entry: compile to `ae_mir::Body` and run with a host.

use std::path::Path;

use ae_mir::{BuiltinHost, MirEvalError, eval_module_with_host};

use super::compile_path_pure_mir_bodies_with_imports;
use crate::frontend::PackageImports;

const INTERP_STEP_LIMIT: usize = 5_000_000;
const INTERP_CALL_DEPTH: usize = 256;

/// Interprets `path` through pure MIR and a builtin host.
pub fn interpret_pure_mir_path_with_args(
    path: &Path,
    imports: &PackageImports,
    args: &[String],
) -> Result<(String, u8), (String, String)> {
    let bodies = compile_path_pure_mir_bodies_with_imports(path, imports)
        .map_err(|e| (String::new(), e))?;
    let mut host = BuiltinHost::new(args.to_vec());
    match eval_module_with_host(
        &bodies,
        "main",
        &[],
        INTERP_STEP_LIMIT,
        INTERP_CALL_DEPTH,
        &mut host,
    ) {
        Ok(_) => Ok((host.stdout_text(), host.exit_code().unwrap_or(0))),
        Err(MirEvalError::ProgramExit { code }) => Ok((host.stdout_text(), code)),
        Err(err) => Err((host.stdout_text(), err.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(name)
    }

    #[test]
    fn pure_mir_interp_prints_hello() {
        let path = fixture("examples/hello.ae");
        let (out, code) = interpret_pure_mir_path_with_args(
            &path,
            &PackageImports::new(),
            &[path.display().to_string()],
        )
        .unwrap_or_else(|(_, err)| panic!("{err}"));
        assert_eq!(code, 0);
        assert_eq!(out, "42\n");
    }

    #[test]
    fn pure_mir_interp_struct_mut_borrow() {
        let path = fixture("tests/run/struct_mut_borrow.ae");
        let expected = std::fs::read_to_string(path.with_extension("stdout"))
            .unwrap()
            .replace("\r\n", "\n");
        let (out, code) = interpret_pure_mir_path_with_args(
            &path,
            &PackageImports::new(),
            &[path.display().to_string()],
        )
        .unwrap_or_else(|(_, err)| panic!("{err}"));
        assert_eq!(code, 0);
        assert_eq!(out.replace("\r\n", "\n"), expected);
    }

    #[test]
    fn pure_mir_interp_agent_config() {
        let path = fixture("tests/run/agent_config.ae");
        let expected = std::fs::read_to_string(path.with_extension("stdout"))
            .unwrap()
            .replace("\r\n", "\n");
        let (out, code) = interpret_pure_mir_path_with_args(
            &path,
            &PackageImports::new(),
            &[path.display().to_string()],
        )
        .unwrap_or_else(|(_, err)| panic!("{err}"));
        assert_eq!(code, 0);
        assert_eq!(out.replace("\r\n", "\n"), expected);
    }

    #[test]
    fn pure_mir_interp_string_map() {
        let path = fixture("tests/run/string_map.ae");
        let expected = std::fs::read_to_string(path.with_extension("stdout"))
            .unwrap()
            .replace("\r\n", "\n");
        let (out, code) = interpret_pure_mir_path_with_args(
            &path,
            &PackageImports::new(),
            &[path.display().to_string()],
        )
        .unwrap_or_else(|(_, err)| panic!("{err}"));
        assert_eq!(code, 0);
        assert_eq!(out.replace("\r\n", "\n"), expected);
    }

    #[test]
    fn pure_mir_interp_agent_auth() {
        let path = fixture("tests/run/agent_auth.ae");
        let expected = std::fs::read_to_string(path.with_extension("stdout"))
            .unwrap()
            .replace("\r\n", "\n");
        let (out, code) = interpret_pure_mir_path_with_args(
            &path,
            &PackageImports::new(),
            &[path.display().to_string()],
        )
        .unwrap_or_else(|(_, err)| panic!("{err}"));
        assert_eq!(code, 0);
        assert_eq!(out.replace("\r\n", "\n"), expected);
    }

    #[test]
    fn pure_mir_interp_tcp_epoll_drain() {
        let path = fixture("tests/run/tcp_epoll_drain.ae");
        let expected = std::fs::read_to_string(path.with_extension("stdout"))
            .unwrap()
            .replace("\r\n", "\n");
        let (out, code) = interpret_pure_mir_path_with_args(
            &path,
            &PackageImports::new(),
            &[path.display().to_string()],
        )
        .unwrap_or_else(|(_, err)| panic!("{err}"));
        assert_eq!(code, 0);
        assert_eq!(out.replace("\r\n", "\n"), expected);
    }

    #[test]
    fn pure_mir_interp_tcp_echo() {
        let path = fixture("tests/run/tcp_echo.ae");
        let expected = std::fs::read_to_string(path.with_extension("stdout"))
            .unwrap()
            .replace("\r\n", "\n");
        let (out, code) = interpret_pure_mir_path_with_args(
            &path,
            &PackageImports::new(),
            &[path.display().to_string()],
        )
        .unwrap_or_else(|(_, err)| panic!("{err}"));
        assert_eq!(code, 0);
        assert_eq!(out.replace("\r\n", "\n"), expected);
    }

    #[test]
    fn pure_mir_interp_agent_file_tree() {
        let path = fixture("tests/run/agent_file_tree.ae");
        let expected = std::fs::read_to_string(path.with_extension("stdout"))
            .unwrap()
            .replace("\r\n", "\n");
        let (out, code) = interpret_pure_mir_path_with_args(
            &path,
            &PackageImports::new(),
            &[path.display().to_string()],
        )
        .unwrap_or_else(|(_, err)| panic!("{err}"));
        assert_eq!(code, 0);
        assert_eq!(out.replace("\r\n", "\n"), expected);
    }

    fn assert_run(name: &str) {
        let path = fixture(&format!("tests/run/{name}"));
        let expected = std::fs::read_to_string(path.with_extension("stdout"))
            .unwrap()
            .replace("\r\n", "\n");
        let (out, code) = interpret_pure_mir_path_with_args(
            &path,
            &PackageImports::new(),
            &[path.display().to_string()],
        )
        .unwrap_or_else(|(_, err)| panic!("{name}: {err}"));
        assert_eq!(code, 0, "{name}");
        assert_eq!(out.replace("\r\n", "\n"), expected, "{name}");
    }

    #[test]
    fn pure_mir_interp_drop_option_field() {
        assert_run("drop_option_field.ae");
    }

    #[test]
    fn pure_mir_interp_unicode_width() {
        assert_run("unicode_width.ae");
    }

    #[test]
    fn pure_mir_interp_udp_echo() {
        assert_run("udp_echo.ae");
    }

    #[test]
    fn pure_mir_interp_lines_crlf() {
        assert_run("lines_crlf.ae");
    }

    #[test]
    #[ignore]
    fn pure_mir_interp_run_coverage() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let _ = std::env::set_current_dir(&root);
        let run_dir = root.join("tests/run");
        let mut ok = 0usize;
        let mut fail = 0usize;
        let mut failures = Vec::new();
        let mut entries: Vec<_> = std::fs::read_dir(&run_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("ae"))
            .collect();
        entries.sort();
        for path in entries {
            let expected_path = path.with_extension("stdout");
            let expected = std::fs::read_to_string(&expected_path)
                .unwrap_or_default()
                .replace("\r\n", "\n");
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                interpret_pure_mir_path_with_args(
                    &path,
                    &PackageImports::new(),
                    &[path.display().to_string()],
                )
            }));
            let ran = match ran {
                Ok(result) => result,
                Err(_) => Err((String::new(), "interpreter panicked".to_string())),
            };
            let expected_exit = std::fs::read_to_string(path.with_extension("exit"))
                .ok()
                .and_then(|text| text.trim().parse::<u8>().ok())
                .unwrap_or(0);
            let expected_err = std::fs::read_to_string(path.with_extension("stderr"))
                .unwrap_or_default()
                .replace("\r\n", "\n");
            let matched = match &ran {
                Ok((out, code)) => {
                    expected_exit == 0
                        && *code == 0
                        && out.replace("\r\n", "\n") == expected
                }
                Err((_, err)) => {
                    expected_exit != 0 && err.replace("\r\n", "\n").trim() == expected_err.trim()
                }
            };
            if matched {
                ok += 1;
            } else {
                fail += 1;
                match ran {
                    Ok((out, code)) => failures.push(format!(
                        "{}: code={code} out={out:?} expected={expected:?}",
                        path.file_name().unwrap().to_string_lossy()
                    )),
                    Err((_, err)) => failures.push(format!(
                        "{}: {err} expected_err={expected_err:?}",
                        path.file_name().unwrap().to_string_lossy()
                    )),
                }
            }
        }
        eprintln!("pure MIR interp coverage: ok={ok} fail={fail}");
        for line in &failures {
            eprintln!("  {line}");
        }
        assert!(fail == 0 || ok > 0, "coverage probe");
    }
}
