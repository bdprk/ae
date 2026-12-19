use std::{ffi::OsString, fs, path::{Path, PathBuf}};

use ae_compiler::{frontend, sha256};

use crate::cache::cache_command;
use crate::package;

use super::check::{run_check_json, run_check_render};
use super::fmt_cmd::{cmd_fmt, cmd_vet};
use super::pkg::{
    cmd_add, cmd_deps, cmd_init, cmd_new, cmd_publish, cmd_remove, cmd_update, cmd_vendor,
};
use super::tools::{
    cmd_bindgen, cmd_doc, cmd_explain, cmd_fix, cmd_lsp, cmd_release, cmd_test, cmd_version,
};
use super::run::{run_source_with_target, BuildTarget};
use super::{
    bench_command, ArtifactKind, Backend, Failure, Profile, RunRequest,
};

pub(crate) const USAGE: &str = "usage: ae <check|emit-c|emit-pure-c|emit-pure-mir|emit-wat|emit-tree|emit-cfg|emit-mir|emit-resolve|emit-types|emit-hir|emit-ast> [source.ae|project]
       ae check --json [source.ae|project]
       ae check --render [source.ae|project]
       ae fmt [--check] <source.ae|directory>
       ae clean
       ae vet [source.ae|project]
       ae bench [source.ae|project]
       ae publish [project] --registry <dir>
       ae vendor [project] [--dir <vendor>]
       ae test [source.ae|project] [filter] [--pure|--legacy|--interp]
       ae run [source.ae|project] [--release|--interp] [--pure|--legacy] [-- <program args>]
       ae emit-wat [--wasi] [source.ae|project]
       ae build [source.ae|project] -o <output> [--debug] [--pure|--legacy] [--shared] [--target=wasm32|wasm32-wasi]
       ae cache [dir|clear|stats]
       ae fix --migrate <file.ae|project>
       ae bindgen <header.h> [-o <out.ae>]
       ae deps [source.ae|project]
       ae new <directory>
       ae init [directory]
       ae doc [--test] [source.ae|project]
       ae explain <E0000>
       ae add <path>
       ae remove <name>
       ae update [project]
       ae lsp
       ae release manifest <dir> -o <manifest> | verify <manifest> [dir]
       ae version [--json]
       ae --version [--json]
       ae help | --help | -h";

/// Every `.ae` file under `dir`, recursively. Hidden directories, `target`,
/// `worktrees` and `_cache` are skipped: they are build outputs, not source.
pub(crate) fn collect_ae_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), Failure> {
    let entries = fs::read_dir(dir)
        .map_err(|e| Failure { code: 1, message: format!("cannot read {}: {e}", dir.display()) })?;
    for entry in entries {
        let entry = entry.map_err(|e| Failure {
            code: 1,
            message: format!("cannot read {}: {e}", dir.display()),
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|e| Failure {
            code: 1,
            message: format!("cannot inspect {}: {e}", path.display()),
        })?;
        if file_type.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || matches!(name.as_ref(), "target" | "worktrees" | "_cache") {
                continue;
            }
            collect_ae_files(&path, out)?;
        } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == "ae") {
            out.push(path);
        }
    }
    Ok(())
}

/// Select the compilation backend from explicit CLI flags (`--pure`, `--legacy`)
/// and the `AE_BACKEND` environment variable. Pure-MIR is the default;
/// explicit flags always override `AE_BACKEND`.
pub(super) fn resolve_backend(has_pure: bool, has_legacy: bool) -> Backend {
    if has_legacy {
        Backend::Legacy
    } else if has_pure {
        Backend::Pure
    } else if std::env::var("AE_BACKEND").as_deref() == Ok("legacy") {
        Backend::Legacy
    } else {
        Backend::Pure
    }
}

fn parse_build_target_value(value: &str) -> Result<BuildTarget, Failure> {
    match value {
        "wasm32" => Ok(BuildTarget::Wasm32),
        "wasm32-wasi" => Ok(BuildTarget::Wasm32Wasi),
        other => Err(Failure::usage(format!(
            "unsupported --target '{other}' (supported: wasm32, wasm32-wasi)\n{USAGE}"
        ))),
    }
}

fn extract_build_target(args: &mut Vec<OsString>) -> Result<BuildTarget, Failure> {
    let mut target = BuildTarget::Native;
    let mut kept = Vec::with_capacity(args.len());
    let mut iter = std::mem::take(args).into_iter();
    if let Some(cmd) = iter.next() {
        kept.push(cmd);
    }
    while let Some(arg) = iter.next() {
        let Some(s) = arg.to_str() else {
            kept.push(arg);
            continue;
        };
        if s == "--target" {
            let next = iter.next().ok_or_else(|| {
                Failure::usage(format!(
                    "missing value for --target (supported: wasm32, wasm32-wasi)\n{USAGE}"
                ))
            })?;
            let val = next
                .to_str()
                .ok_or_else(|| Failure::usage("target must be UTF-8"))?;
            target = parse_build_target_value(val)?;
        } else if let Some(val) = s.strip_prefix("--target=") {
            target = parse_build_target_value(val)?;
        } else {
            kept.push(arg);
        }
    }
    *args = kept;
    Ok(target)
}

pub(crate) fn run(args: Vec<OsString>) -> Result<u8, Failure> {
    if args.is_empty() {
        return Err(Failure::usage(USAGE));
    }
    // `ae --version` / `ae -V` is the conventional spelling of `ae version`;
    // `ae --version --json` maps to `ae version --json`.
    if args.first().is_some_and(|arg| arg == "--version" || arg == "-V") {
        let mut mapped = Vec::with_capacity(args.len());
        mapped.push(OsString::from("version"));
        mapped.extend(args.into_iter().skip(1));
        return cmd_version(&mapped);
    }
    let cmd = args[0]
        .to_str()
        .ok_or(Failure::usage("command must be UTF-8"))?
        .to_owned();
    // `help` is the conventional way to ask for the command list; it is not a
    // compile action, so it prints the usage to stdout and succeeds.
    if matches!(cmd.as_str(), "help" | "--help" | "-h") {
        println!("{USAGE}");
        return Ok(0);
    }
    const COMMANDS: [&str; 36] = [
        "check",
        "emit-c",
        "emit-pure-c",
        "emit-pure-mir",
        "emit-wat",
        "emit-tree",
        "emit-cfg",
        "emit-mir",
        "emit-resolve",
        "emit-types",
        "emit-hir",
        "emit-ast",
        "emit-tokens",
        "run",
        "build",
        "test",
        "fmt",
        "cache",
        "clean",
        "vet",
        "bench",
        "publish",
        "vendor",
        "new",
        "init",
        "update",
        "deps",
        "version",
        "doc",
        "explain",
        "add",
        "remove",
        "lsp",
        "fix",
        "bindgen",
        "release",
    ];
    if !COMMANDS.contains(&cmd.as_str()) {
        return Err(Failure::usage(format!("unknown command: {cmd}\n{USAGE}")));
    }
    let mut args = args;
    let offline = matches!(cmd.as_str(), "check" | "build" | "run" | "test")
        && args.iter().any(|arg| arg.to_str() == Some("--offline"));
    if matches!(cmd.as_str(), "check" | "build" | "run" | "test") {
        args.retain(|arg| arg.to_str() != Some("--offline"));
    }
    let entry_options = package::EntryOptions { offline, dev: false };
    match cmd.as_str() {
        "lsp" => return cmd_lsp(),
        "version" => return cmd_version(&args),
        "new" => return cmd_new(&args),
        "add" => return cmd_add(&args),
        "remove" => return cmd_remove(&args),
        "explain" => return cmd_explain(&args),
        "doc" => return cmd_doc(&args),
        "init" => return cmd_init(&args),
        "cache" => return cache_command(args.get(1), args.get(2)).map_err(Failure::from),
        "clean" => {
            if args.len() != 1 {
                return Err(Failure::usage("usage: ae clean"));
            }
            return cache_command(Some(&OsString::from("clear")), None).map_err(Failure::from);
        }
        "vendor" => return cmd_vendor(&args),
        "bench" => {
            if args.len() > 2 {
                return Err(Failure::usage("usage: ae bench [source.ae|project]"));
            }
            return bench_command(args.get(1)).map_err(Failure::from);
        }
        "publish" => return cmd_publish(&args),
        "vet" => return cmd_vet(&args),
        "fmt" => return cmd_fmt(&args),
        "test" => return cmd_test(&args, entry_options.offline),
        "update" => return cmd_update(&args),
        "deps" => return cmd_deps(&args),
        "release" => return cmd_release(&args),
        "fix" => return cmd_fix(&args),
        "bindgen" => return cmd_bindgen(&args),
        _ => {}
    }

    // `check --json <file>` is the documented spelling; `check <file> --json`
    // is accepted too because both readings are natural and the flag has no
    // other position to be confused with.
    let json_check = match (cmd.as_str(), &args[1..]) {
        ("check", [flag]) if flag == "--json" => Some(package::discover_manifest()),
        ("check", [flag, input]) | ("check", [input, flag]) if flag == "--json" => {
            Some(Ok(PathBuf::from(input)))
        }
        _ => None,
    };
    if let Some(source) = json_check {
        return Ok(run_check_json(source, entry_options));
    }

    // `check --render` spells both ways like `--json`.
    let render_check = match (cmd.as_str(), &args[1..]) {
        ("check", [flag]) if flag == "--render" => Some(package::discover_manifest()),
        ("check", [flag, input]) | ("check", [input, flag]) if flag == "--render" => {
            Some(Ok(PathBuf::from(input)))
        }
        _ => None,
    };
    if let Some(source) = render_check {
        return Ok(run_check_render(source, entry_options));
    }

    // `build` / `run` / `test` default to the pure-MIR C backend (ADR-0237);
    // `--legacy` forces the legacy MIR backend, `--pure` forces pure-MIR, and
    // `AE_BACKEND=legacy|pure` selects the same thing without a flag.
    let has_pure = args.iter().any(|a| a.to_str() == Some("--pure"));
    let has_legacy = args.iter().any(|a| a.to_str() == Some("--legacy"));
    let backend = if matches!(cmd.as_str(), "build" | "run") {
        resolve_backend(has_pure, has_legacy)
    } else {
        Backend::Legacy
    };
    args.retain(|a| a.to_str() != Some("--pure") && a.to_str() != Some("--legacy"));

    let shared = cmd == "build" && args.iter().any(|a| a.to_str() == Some("--shared"));
    args.retain(|a| a.to_str() != Some("--shared"));

    let wasi = cmd == "emit-wat" && args.iter().any(|a| a.to_str() == Some("--wasi"));
    if cmd == "emit-wat" {
        args.retain(|a| a.to_str() != Some("--wasi"));
    }

    let target = if cmd == "build" {
        extract_build_target(&mut args)?
    } else if wasi {
        BuildTarget::Wasm32Wasi
    } else {
        BuildTarget::Native
    };
    let target_flag = match target {
        BuildTarget::Native => None,
        BuildTarget::Wasm32 => Some("wasm32"),
        BuildTarget::Wasm32Wasi => Some("wasm32-wasi"),
    };
    if let Some(target_name) = target_flag {
        if has_legacy {
            return Err(Failure::usage(format!(
                "--target={target_name} cannot be combined with --legacy\n{USAGE}"
            )));
        }
        if shared {
            return Err(Failure::usage(format!(
                "--target={target_name} cannot be combined with --shared\n{USAGE}"
            )));
        }
    }

    let first = args.get(1).and_then(|arg| arg.to_str());
    let implicit_project = match cmd.as_str() {
        "check" | "emit-c" | "emit-pure-c" | "emit-pure-mir" | "emit-wat" | "emit-tree"
        | "emit-cfg" | "emit-mir" | "emit-resolve" | "emit-types" | "emit-hir" | "emit-ast"
        | "emit-tokens" => args.len() == 1,
        "run" => {
            args.len() == 1
                || matches!(first, Some("--release" | "--debug" | "--interp" | "--"))
        }
        "build" => {
            args.len() == 1
                || matches!(first, Some("-o" | "--release" | "--debug" | "--shared"))
        }
        _ => false,
    };
    if implicit_project {
        args.insert(1, package::discover_manifest()?.into_os_string());
    }
    if args.len() < 2 {
        return Err(Failure::usage(USAGE));
    }

    // `run` forwards everything after `--` to the program.
    let mut program_args: Vec<OsString> = Vec::new();
    if let Some(at) = args.iter().position(|a| a.to_str() == Some("--")) {
        program_args = args.split_off(at + 1);
        args.pop();
        if cmd != "run" {
            return Err(Failure::usage(format!(
                "'{cmd}' does not take program arguments\n{USAGE}"
            )));
        }
    }

    let interp_run = cmd == "run"
        && args.len() == 3
        && args.last().and_then(|a| a.to_str()) == Some("--interp");
    if interp_run {
        let package::PackageEntry {
            path: input,
            imports,
            ..
        } = package::entry_path_with(Path::new(&args[1]), entry_options)?;
        let input = input.as_path();
        let mut program_argv: Vec<String> = vec![args[1].to_string_lossy().into_owned()];
        program_argv.extend(program_args.iter().map(|a| a.to_string_lossy().into_owned()));
        match frontend::interpret_path_with_args(input, &imports, &program_argv) {
            Ok((out, code)) => {
                print!("{out}");
                return Ok(code);
            }
            Err((out, msg)) => {
                print!("{out}");
                return Err(msg.into());
            }
        }
    }

    let level = match args.last().and_then(|a| a.to_str()) {
        Some("--release") => Some(true),
        Some("--debug") => Some(false),
        _ => None,
    };
    let release = match cmd.as_str() {
        "build" => level.unwrap_or(true),
        _ => level.unwrap_or(false),
    };
    let output = match cmd.as_str() {
        "check" | "emit-c" | "emit-pure-c" | "emit-pure-mir" | "emit-wat" | "emit-tree"
        | "emit-cfg" | "emit-mir" | "emit-resolve" | "emit-types" | "emit-hir" | "emit-ast"
        | "emit-tokens" | "run"
            if args.len() == 2 =>
        {
            None
        }
        "run" if level.is_some() => None,
        "build"
            if args.len() >= 4
                && args[2] == "-o"
                && (args.len() == 4
                    || (args.len() == 5
                        && matches!(
                            args[4].to_str(),
                            Some("--debug" | "--release" | "--shared")
                        ))) =>
        {
            Some(PathBuf::from(&args[3]))
        }
        "check" | "emit-c" | "emit-pure-c" | "emit-pure-mir" | "emit-wat" | "emit-tree"
        | "emit-cfg" | "emit-mir" | "emit-resolve" | "emit-types" | "emit-hir" | "emit-ast"
        | "emit-tokens" | "run" | "build" => return Err(Failure::usage(USAGE)),
        _ => return Err(Failure::usage(format!("unknown command: {cmd}\n{USAGE}"))),
    };
    let package::PackageEntry {
        path: input,
        imports,
        lock,
    } = package::entry_path_with(Path::new(&args[1]), entry_options)?;
    let import_key = sha256::hex(format!("{imports:?}").as_bytes());
    run_source_with_target(
        RunRequest {
            cmd: &cmd,
            input: &input,
            output,
            program_args: &program_args,
            profile: if release { Profile::Release } else { Profile::Debug },
            backend,
            artifact: if shared { ArtifactKind::Shared } else { ArtifactKind::Executable },
            import_key: &import_key,
            imports: &imports,
            lock: lock.filter(|_| cmd == "build"),
        },
        target,
    )
    .map_err(Failure::from)
}
