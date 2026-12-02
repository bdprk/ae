use std::{env, ffi::OsString, fs, path::{Path, PathBuf}, process::ExitCode, time::Instant};

use ae_compiler::{fmt, frontend, sha256};
mod cache;
mod cli;
mod migrate;
mod package;
mod release;
mod render;
mod frontend_cache;
mod bindgen;

use cache::cache_command;
use cli::{bench_command, diagnostic_json, doc_render, doc_test, run_source, run_tests, structured_diagnostic_json, timings_enabled, Failure};
// The package manager stages writes through the same temporary-directory helper.
pub(crate) use cli::TempDir;

pub(crate) const USAGE: &str = "usage: ae <check|emit-c|emit-pure-c|emit-pure-mir|emit-tree|emit-cfg|emit-mir|emit-resolve|emit-types|emit-hir|emit-ast> [source.ae|project]
       ae check --json [source.ae|project]
       ae check --render [source.ae|project]
       ae fmt [--check] <source.ae|directory>
       ae clean
       ae vet [source.ae|project]
       ae bench [source.ae|project]
       ae publish [project] --registry <dir>
       ae vendor [project] [--dir <vendor>]
       ae test [source.ae|project] [filter] [--interp]
       ae run [source.ae|project] [--release|--interp] [--pure] [-- <program args>]
       ae build [source.ae|project] -o <output> [--debug] [--pure] [--shared]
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
       ae version [--json]";

/// Every `.ae` file under `dir`, recursively. Hidden directories, `target`,
/// `worktrees` and `_cache` are skipped: they are build outputs, not source.
pub(crate) fn collect_ae_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), Failure> {
    let entries = fs::read_dir(dir)
        .map_err(|e| Failure { code: 1, message: format!("cannot read {}: {e}", dir.display()) })?;
    for entry in entries {
        let entry = entry.map_err(|e| Failure { code: 1, message: format!("cannot read {}: {e}", dir.display()) })?;
        let path = entry.path();
        let file_type = entry.file_type()
            .map_err(|e| Failure { code: 1, message: format!("cannot inspect {}: {e}", path.display()) })?;
        if file_type.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || matches!(name.as_ref(), "target" | "worktrees" | "_cache") { continue; }
            collect_ae_files(&path, out)?;
        } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == "ae") {
            out.push(path);
        }
    }
    Ok(())
}

fn run(args: Vec<OsString>) -> Result<u8, Failure> {
    if args.is_empty() { return Err(Failure::usage(USAGE)); }
    let cmd = args[0].to_str().ok_or(Failure::usage("command must be UTF-8"))?.to_owned();
    const COMMANDS: [&str; 35] = [
        "check", "emit-c", "emit-pure-c", "emit-pure-mir", "emit-tree", "emit-cfg", "emit-mir", "emit-resolve", "emit-types", "emit-hir", "emit-ast", "emit-tokens", "run", "build", "test",
        "fmt", "cache", "clean", "vet", "bench", "publish", "vendor", "new", "init", "update", "deps", "version", "doc", "explain",
        "add", "remove", "lsp", "fix", "bindgen", "release",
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
    if cmd == "lsp" {
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        ae_compiler::lsp::run_lsp_loop(stdin.lock(), stdout.lock())
            .map_err(|e| Failure { code: 1, message: format!("lsp error: {e}") })?;
        return Ok(0);
    }
    if cmd == "version" {
        if args.len() == 2 && args[1].to_str() == Some("--json") {
            println!("{{\"name\":\"ae\",\"version\":\"{}\",\"target_os\":\"{}\",\"target_arch\":\"{}\"}}",
                env!("CARGO_PKG_VERSION"), env::consts::OS, env::consts::ARCH);
            return Ok(0);
        }
        if args.len() != 1 { return Err(Failure::usage(USAGE)); }
        println!("ae {} ({}, {})", env!("CARGO_PKG_VERSION"),
            if cfg!(windows) { "windows" } else { "unix" },
            if cfg!(target_arch = "x86_64") { "x86-64" } else { "other-arch" });
        return Ok(0);
    }
    if cmd == "new" {
        if args.len() != 2 { return Err(Failure::usage(USAGE)); }
        let directory = Path::new(&args[1]);
        package::create_project(directory)?;
        println!("created package in {}", directory.display());
        return Ok(0);
    }
    if cmd == "add" {
        if args.len() != 2 { return Err(Failure::usage(USAGE)); }
        let manifest = package::discover_manifest()?;
        println!("{}", package::add_dependency(&manifest, Path::new(&args[1]))?);
        return Ok(0);
    }
    if cmd == "remove" {
        if args.len() != 2 { return Err(Failure::usage(USAGE)); }
        let alias = args[1].to_str().ok_or(Failure::usage("dependency name must be UTF-8"))?;
        let manifest = package::discover_manifest()?;
        println!("{}", package::remove_dependency(&manifest, alias)?);
        return Ok(0);
    }
    if cmd == "explain" {
        if args.len() != 2 { return Err(Failure::usage(USAGE)); }
        let code = args[1].to_str()
            .ok_or(Failure::usage("error code must be UTF-8"))?
            .to_ascii_uppercase();
        return match frontend::explain(&code) {
            Some(text) => { println!("{code}: {text}"); Ok(0) }
            None => Err(Failure::usage(format!("unknown error code '{code}'; run ae explain with a code from a diagnostic\n{USAGE}"))),
        };
    }
    if cmd == "doc" {
        let mut test = false;
        let mut rest: Vec<&OsString> = Vec::new();
        for arg in args.iter().skip(1) {
            if arg.to_str() == Some("--test") { test = true; } else { rest.push(arg); }
        }
        if rest.len() > 1 { return Err(Failure::usage(USAGE)); }
        let entry = match rest.first() {
            Some(input) => package::entry_path(Path::new(input))?,
            None => package::entry_path(&package::discover_manifest()?)?,
        };
        let source = fs::read_to_string(&entry.path)
            .map_err(|error| format!("{}: {error}", entry.path.display()))?;
        return if test { doc_test(&entry.path, &source) } else { doc_render(&entry.path, &source) };
    }
    if cmd == "init" {
        if args.len() > 2 { return Err(Failure::usage(USAGE)); }
        let directory = args.get(1).map_or_else(|| PathBuf::from("."), PathBuf::from);
        package::init_project(&directory)?;
        println!("initialized package in {}", directory.display());
        return Ok(0);
    }
    if cmd == "cache" { return cache_command(args.get(1), args.get(2)).map_err(Failure::from); }
    if cmd == "clean" {
        if args.len() != 1 { return Err(Failure::usage("usage: ae clean")); }
        return cache_command(Some(&OsString::from("clear")), None).map_err(Failure::from);
    }
    if cmd == "vendor" {
        let mut project: Option<PathBuf> = None;
        let mut directory = PathBuf::from("vendor");
        let mut at = 1;
        while at < args.len() {
            if args[at].to_str() == Some("--dir") {
                let Some(path) = args.get(at + 1) else { return Err(Failure::usage("vendor: --dir needs a path")); };
                directory = PathBuf::from(path);
                at += 2;
            } else if project.is_none() {
                project = Some(PathBuf::from(&args[at]));
                at += 1;
            } else {
                return Err(Failure::usage("usage: ae vendor [project] [--dir <vendor>]"));
            }
        }
        let input = match project { Some(project) => project, None => package::discover_manifest()? };
        println!("{}", package::vendor_package(&input, &directory)?);
        return Ok(0);
    }
    if cmd == "bench" {
        if args.len() > 2 { return Err(Failure::usage("usage: ae bench [source.ae|project]")); }
        return bench_command(args.get(1)).map_err(Failure::from);
    }
    if cmd == "publish" {
        // `ae publish [project] --registry <dir>`: the v1 registry is a local
        // directory; HTTP transport is intentionally not part of this slice.
        let mut registry: Option<PathBuf> = None;
        let mut rest: Vec<&OsString> = Vec::new();
        let mut at = 1;
        while at < args.len() {
            let arg = args[at].to_str().unwrap_or_default();
            if arg == "--registry" {
                let Some(path) = args.get(at + 1) else {
                    return Err(Failure::usage("usage: ae publish [project] --registry <dir>"));
                };
                registry = Some(PathBuf::from(path));
                at += 2;
            } else if arg.starts_with("--") {
                return Err(Failure::usage("usage: ae publish [project] --registry <dir>"));
            } else {
                rest.push(&args[at]);
                at += 1;
            }
        }
        let Some(registry) = registry else {
            return Err(Failure::usage("usage: ae publish [project] --registry <dir>"));
        };
        if rest.len() > 1 {
            return Err(Failure::usage("usage: ae publish [project] --registry <dir>"));
        }
        let input = match rest.first() {
            Some(input) => PathBuf::from(input),
            None => package::discover_manifest()?,
        };
        let manifest = package::manifest_path(&input).ok_or_else(|| {
            Failure::usage(format!("{} is not a package directory or ae.toml", input.display()))
        })?;
        // Resolve the package once so a broken manifest or dependency graph is
        // reported before anything is written to the registry.
        let _ = package::entry_path(&manifest)?;
        println!("{}", package::publish_archive(&manifest, &registry)?);
        return Ok(0);
    }
    if cmd == "vet" {
        if args.len() > 2 { return Err(Failure::usage("usage: ae vet [source.ae|project]")); }
        let input = match args.get(1) {
            Some(input) => PathBuf::from(input),
            None => package::discover_manifest()?,
        };
        let entry = package::entry_path(&input)?;
        let target = if input.is_dir() {
            input.join("src")
        } else if input.file_name().is_some_and(|name| name == "ae.toml") {
            input.parent().unwrap_or(Path::new(".")).join("src")
        } else {
            input.clone()
        };
        let files = if target.is_dir() {
            let mut files = Vec::new();
            collect_ae_files(&target, &mut files)?;
            files
        } else {
            vec![target]
        };
        let mut bad = 0usize;
        for file in &files {
            if fmt::fmt_check_path(file)? {
                eprintln!("would reformat {}", file.display());
                bad += 1;
            }
        }
        if bad > 0 { return Ok(1); }
        frontend::check_path_with_imports(&entry.path, &entry.imports)?;
        println!("vet: ok ({} file(s))", files.len());
        return Ok(0);
    }
    if cmd == "fmt" {
        let mut check = false;
        let mut rest: Vec<&OsString> = Vec::new();
        for arg in args.iter().skip(1) {
            if arg.to_str() == Some("--check") { check = true; } else { rest.push(arg); }
        }
        if rest.len() != 1 { return Err(Failure::usage(USAGE)); }
        let started = Instant::now();
        let target = Path::new(rest[0]);
        // A directory formats/checks every `.ae` file beneath it (one run for
        // a package tree); a file keeps the single-file behaviour.
        let files = if target.is_dir() {
            let mut files = Vec::new();
            collect_ae_files(target, &mut files)?;
            files.sort();
            files
        } else {
            vec![target.to_path_buf()]
        };
        if check {
            let mut would_change = 0usize;
            for path in &files {
                if fmt::fmt_check_path(path)? {
                    eprintln!("would reformat {}", path.display());
                    would_change += 1;
                }
            }
            if timings_enabled() {
                eprintln!("ae timing: fmt_check_ms={:.3} (files={}, would_change={would_change})", started.elapsed().as_secs_f64() * 1000.0, files.len());
            }
            return Ok(if would_change > 0 { 1 } else { 0 });
        }
        let mut any_changed = false;
        for path in &files {
            any_changed |= fmt::fmt_path(path)?;
        }
        if timings_enabled() {
            eprintln!("ae timing: fmt_ms={:.3} (files={}, changed={any_changed})", started.elapsed().as_secs_f64() * 1000.0, files.len());
        }
        return Ok(0);
    }
    if cmd == "test" {
        let mut use_interp = false;
        let mut rest: Vec<&OsString> = Vec::new();
        for arg in args.iter().skip(1) {
            if arg.to_str() == Some("--interp") {
                use_interp = true;
            } else {
                rest.push(arg);
            }
        }
        if rest.len() > 2 { return Err(Failure::usage(USAGE)); }
        let filter = match rest.get(1).and_then(|a| a.to_str()) {
            Some(filter) => Some(filter.to_owned()),
            // A non-UTF-8 filter cannot match any UTF-8 test name; say so
            // instead of silently running everything.
            None if rest.len() == 2 => return Err(Failure::usage("test filter must be valid UTF-8")),
            None => None,
        };
        let input = match rest.first() {
            Some(input) => PathBuf::from(input),
            None => package::discover_manifest()?,
        };
        let is_package = package::manifest_path(&input).is_some();
        let package::PackageEntry { mut path, imports, .. } = package::entry_path_with(
            &input,
            package::EntryOptions { offline: entry_options.offline, dev: true },
        )?;
        if is_package {
            path.set_file_name("test.ae");
        }
        return run_tests(&path, filter.as_deref(), use_interp, &imports)
            .map_err(Failure::from);
    }
    if cmd == "update" {
        let manifest = match &args[1..] {
            [] => package::discover_manifest()?,
            [input] => package::manifest_path(Path::new(input)).ok_or("expected a package directory or ae.toml")?,
            _ => return Err(Failure::usage(USAGE)),
        };
        package::update_lock(&manifest)?;
        return Ok(0);
    }
    if cmd == "deps" {
        let manifest = match &args[1..] {
            [] => Some(package::discover_manifest()?),
            [input] => package::manifest_path(Path::new(input)),
            _ => return Err(Failure::usage(USAGE)),
        };
        let description = match manifest {
            Some(manifest) => package::describe_graph(&manifest)?,
            None => frontend::describe_path(Path::new(&args[1]))?,
        };
        print!("{description}");
        return Ok(0);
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
        // Editor diagnostics: one structured array on stdout, nothing else.
        // Success prints `[]`; lexical recovery may return multiple errors.
        let started = Instant::now();
        #[allow(clippy::result_large_err)]
        let report = match source.and_then(|path| package::entry_path_with(&path, entry_options))
            .map_err(frontend::FrontendError::Legacy)
            .and_then(|entry| frontend::check_path_diagnostic_with_imports(&entry.path, &entry.imports)) {
            Ok(()) => "[]".to_owned(),
            Err(frontend::FrontendError::Legacy(message)) => format!("[{}]", diagnostic_json(&message)),
            Err(frontend::FrontendError::Diagnostic(diagnostic)) => format!("[{}]", structured_diagnostic_json(&diagnostic)),
            Err(frontend::FrontendError::Diagnostics(diagnostics) | frontend::FrontendError::LexDiagnostics(diagnostics)) => format!("[{}]", diagnostics.iter().map(structured_diagnostic_json).collect::<Vec<_>>().join(",")),
        };
        println!("{report}");
        if timings_enabled() {
            eprintln!("ae timing: frontend_ms={:.3}", started.elapsed().as_secs_f64() * 1000.0);
        }
        return Ok(if report == "[]" { 0 } else { 1 });
    }
    // `check --render` spells both ways like `--json`. Diagnostics keep the
    // plain `ae: file:line:column: message` line and gain a source
    // snippet whose underline follows the display policy (ADR-0212), so the
    // terminal points at the same token an editor does. A diagnostic without
    // a drawable span (a legacy text message, an unreadable file, a foreign
    // path) prints without a snippet rather than inventing one.
    let render_check = match (cmd.as_str(), &args[1..]) {
        ("check", [flag]) if flag == "--render" => Some(package::discover_manifest()),
        ("check", [flag, input]) | ("check", [input, flag]) if flag == "--render" => {
            Some(Ok(PathBuf::from(input)))
        }
        _ => None,
    };
    if let Some(source) = render_check {
        #[allow(clippy::result_large_err)]
        let outcome = source.and_then(|path| package::entry_path_with(&path, entry_options))
            .map_err(frontend::FrontendError::Legacy)
            .and_then(|entry| frontend::check_path_diagnostic_with_imports(&entry.path, &entry.imports));
        match outcome {
            Ok(()) => return Ok(0),
            Err(frontend::FrontendError::Legacy(message)) => {
                eprintln!("ae: {message}");
                return Ok(1);
            }
            Err(error) => {
                let diagnostics: Vec<frontend::FrontendDiagnostic> = match error {
                    frontend::FrontendError::Diagnostic(diagnostic) => vec![diagnostic],
                    frontend::FrontendError::Diagnostics(diagnostics)
                    | frontend::FrontendError::LexDiagnostics(diagnostics) => diagnostics,
                    frontend::FrontendError::Legacy(_) => unreachable!("handled above"),
                };
                let mut file_cache: std::collections::HashMap<&str, Option<String>> = std::collections::HashMap::new();
                for diagnostic in &diagnostics {
                    eprintln!("ae: {diagnostic}");
                    let Some(label) = &diagnostic.primary else { continue };
                    let span = &label.span;
                    let Some(file) = &span.file else { continue };
                    let text = file_cache
                        .entry(file.as_str())
                        .or_insert_with(|| fs::read_to_string(file).ok());
                    let Some(text) = text.as_deref() else { continue };
                    if let Some(snippet) = render::render_snippet(text, span.line, span.range.start, span.range.end) {
                        eprintln!("{snippet}");
                    }
                }
                return Ok(1);
            }
        }
    }
    // `build --pure` / `run --pure` compile through the pure-MIR C backend
    // (ADR-0237); `--legacy` forces the default legacy MIR backend, and
    // `AE_BACKEND=pure|legacy` selects the same thing without a flag. The
    // flags are removed before the positional parsing below, so `-o`,
    // `--release` and `--debug` keep their existing shapes.
    let backend_env = std::env::var("AE_BACKEND").unwrap_or_default();
    let mut pure = matches!(cmd.as_str(), "build" | "run")
        && (args.iter().any(|a| a.to_str() == Some("--pure")) || backend_env == "pure");
    if args.iter().any(|a| a.to_str() == Some("--legacy")) {
        pure = false;
    }
    args.retain(|a| a.to_str() != Some("--pure") && a.to_str() != Some("--legacy"));
    // `build --shared` links a shared library (M7.1.05) instead of an
    // executable: the same generated C, compiled with -shared (plus -fPIC on
    // POSIX and --export-all-symbols on MinGW), and a `.dll`/`.so` output.
    let shared = cmd == "build" && args.iter().any(|a| a.to_str() == Some("--shared"));
    args.retain(|a| a.to_str() != Some("--shared"));
    // `ae release manifest <dir> -o <file>` / `ae release verify <manifest>
    // [dir]` (M8.2.02): the release manifest lists every artifact with its
    // SHA-256, and verification recomputes the hashes before a tool is
    // trusted. Signatures are the release pipeline's job: it signs this
    // manifest, whose own digest covers every listed hash.
    if cmd == "release" {
        let sub = args.get(1).and_then(|a| a.to_str()).unwrap_or("");
        let mut target: Option<PathBuf> = None;
        let mut directory: Option<PathBuf> = None;
        let mut output: Option<PathBuf> = None;
        let mut at = 2;
        while at < args.len() {
            let arg = args[at].to_str().unwrap_or("");
            if arg == "-o" {
                let Some(path) = args.get(at + 1) else {
                    return Err(Failure::usage("release: -o needs a path"));
                };
                output = Some(PathBuf::from(path));
                at += 2;
            } else if target.is_none() {
                target = Some(PathBuf::from(&args[at]));
                at += 1;
            } else {
                directory = Some(PathBuf::from(&args[at]));
                at += 1;
            }
        }
        match sub {
            "manifest" => {
                let Some(dir) = target else {
                    return Err(Failure::usage("usage: ae release manifest <dir> -o <manifest>"));
                };
                let Some(output) = output else {
                    return Err(Failure::usage("usage: ae release manifest <dir> -o <manifest>"));
                };
                let manifest = release::release_manifest(&dir)?;
                fs::write(&output, manifest)
                    .map_err(|e| format!("cannot write {}: {e}", output.display()))?;
                println!("manifest written to {}", output.display());
                return Ok(0);
            }
            "verify" => {
                let Some(manifest_path) = target else {
                    return Err(Failure::usage("usage: ae release verify <manifest> [dir]"));
                };
                let manifest = fs::read_to_string(&manifest_path)
                    .map_err(|e| format!("cannot read {}: {e}", manifest_path.display()))?;
                let root = directory
                    .or_else(|| manifest_path.parent().map(Path::to_path_buf))
                    .unwrap_or_else(|| PathBuf::from("."));
                release::release_verify(&manifest, &root, &manifest_path)?;
                println!("manifest verified: {}", manifest_path.display());
                return Ok(0);
            }
            other => return Err(Failure::usage(format!(
                "unknown release subcommand '{other}'; expected manifest or verify"
            ))),
        }
    }
    // `ae fix --migrate <file.ae>` (M8.1.04): insert the `use` header for a
    // moved builtin (M8.1.03's table), idempotently. Running it twice leaves
    // the file byte-identical.
    if cmd == "fix" {
        let migrate = args.iter().any(|a| a.to_str() == Some("--migrate"));
        if !migrate {
            return Err(Failure::usage("usage: ae fix --migrate <file.ae|project>"));
        }
        let file = args
            .iter()
            .skip(1)
            .filter_map(|a| a.to_str())
            .find(|a| !a.starts_with('-'))
            .map(PathBuf::from);
        let Some(file) = file else {
            return Err(Failure::usage("usage: ae fix --migrate <file.ae|project>"));
        };
        if file.is_dir() || file.file_name().is_some_and(|name| name == "ae.toml") {
            let (changed, total) = migrate::migrate_package(&file)?;
            if changed == 0 {
                println!("no changes {} ({total} file(s), edition 2026)", file.display());
            } else {
                println!("migrated {changed} of {total} file(s) to edition 2026 in {}", file.display());
            }
            return Ok(0);
        }
        let text = fs::read_to_string(&file)
            .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        let (migrated, changed) = migrate::migrate_source(&text, &file)?;
        if changed {
            fs::write(&file, &migrated)
                .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
            println!("migrated {}", file.display());
        } else {
            println!("no changes {}", file.display());
        }
        return Ok(0);
    }
    // `ae bindgen <header.h> [-o <out.ae>]` (M7.1.01/M7.1.02): parse the
    // supported C header subset and emit AE declarations with layout facts.
    if cmd == "bindgen" {
        let mut header: Option<PathBuf> = None;
        let mut output: Option<PathBuf> = None;
        let mut at = 1;
        while at < args.len() {
            let arg = args[at].to_str().unwrap_or("");
            if arg == "-o" {
                let Some(path) = args.get(at + 1) else {
                    return Err(Failure::usage("bindgen: -o needs a path"));
                };
                output = Some(PathBuf::from(path));
                at += 2;
            } else {
                header = Some(PathBuf::from(&args[at]));
                at += 1;
            }
        }
        let Some(header) = header else {
            return Err(Failure::usage("usage: ae bindgen <header.h> [-o <out.ae>]"));
        };
        let text = fs::read_to_string(&header)
            .map_err(|e| format!("cannot read {}: {e}", header.display()))?;
        let bindings = bindgen::parse_header(&header.display().to_string(), &text)
            .map_err(|e| format!("{}: {e}", header.display()))?;
        match output {
            Some(path) => {
                fs::write(&path, &bindings.source)
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            }
            None => print!("{}", bindings.source),
        }
        return Ok(0);
    }
    let first = args.get(1).and_then(|arg| arg.to_str());
    let implicit_project = match cmd.as_str() {
        "check" | "emit-c" | "emit-pure-c" | "emit-pure-mir" | "emit-tree" | "emit-cfg" | "emit-mir" | "emit-resolve" | "emit-types" | "emit-hir" | "emit-ast" | "emit-tokens" => args.len() == 1,
        "run" => args.len() == 1 || matches!(first, Some("--release" | "--debug" | "--interp" | "--")),
        "build" => first == Some("-o"),
        _ => false,
    };
    if implicit_project {
        args.insert(1, package::discover_manifest()?.into_os_string());
    }
    if args.len() < 2 { return Err(Failure::usage(USAGE)); }
    // `run` forwards everything after `--` to the program, so a script that
    // reads `args()` can be exercised through the toolchain instead of being
    // built and invoked by hand. The split happens before the flags are read,
    // so an optimization flag may sit on either side of the separator.
    let mut program_args: Vec<OsString> = Vec::new();
    if let Some(at) = args.iter().position(|a| a.to_str() == Some("--")) {
        program_args = args.split_off(at + 1);
        args.pop();
        if cmd != "run" { return Err(Failure::usage(format!("'{cmd}' does not take program arguments\n{USAGE}"))); }
    }
    // `build` writes the file a user ships, so it is optimized unless --debug
    // asks for the fast build; `run` is the development loop and stays at -O0
    // unless --release asks for -O2. Same program, same generated C: on the
    // bench workloads -O2 ran 1.34x (text) to 4.05x (sum) faster on Linux and
    // 1.29x (textlazy) to 1.66x (map) on Windows, costing the fresh-cache
    // build +13 to +87 ms on Linux / +41 to +191 ms on Windows on 14-27 KB of
    // generated C, with slightly smaller executables (ADR-59). `build
    // --release` is still accepted: the flag now names the default, and
    // existing scripts pass it.
    let interp_run = cmd == "run" && args.len() == 3 && args.last().and_then(|a| a.to_str()) == Some("--interp");
    if interp_run {
        let package::PackageEntry { path: input, imports, .. } = package::entry_path_with(Path::new(&args[1]), entry_options)?;
        let input = input.as_path();
        // The program's own command line: the source path stands in for the
        // executable name, so `args()` answers what the compiled program
        // answers instead of the compiler's own argument vector.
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
        "check" | "emit-c" | "emit-pure-c" | "emit-pure-mir" | "emit-tree" | "emit-cfg" | "emit-mir" | "emit-resolve" | "emit-types" | "emit-hir" | "emit-ast" | "emit-tokens" | "run" if args.len() == 2 => None,
        "run" if level.is_some() => None,
        "build" if (args.len() == 4 || level.is_some()) && args[2] == "-o" => Some(PathBuf::from(&args[3])),
        "check" | "emit-c" | "emit-pure-c" | "emit-pure-mir" | "emit-tree" | "emit-cfg" | "emit-mir" | "emit-resolve" | "emit-types" | "emit-hir" | "emit-ast" | "emit-tokens" | "run" | "build" => return Err(Failure::usage(USAGE)),
        _ => return Err(Failure::usage(format!("unknown command: {cmd}\n{USAGE}"))),
    };
    let package::PackageEntry { path: input, imports, lock } = package::entry_path_with(Path::new(&args[1]), entry_options)?;
    let import_key = sha256::hex(format!("{imports:?}").as_bytes());
    run_source(&cmd, &input, output, &program_args, release, pure, shared, &import_key, &imports, lock.filter(|_| cmd == "build"))
        .map_err(Failure::from)
}

fn main() -> ExitCode {
    // Parsing, checking, and dropping deep ASTs recurse; give that work a
    // dedicated large stack instead of relying on the OS default for the
    // main thread. Nesting limits still bound recursion explicitly.
    let worker = std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(|| run(env::args_os().skip(1).collect()));
    let result = match worker {
        Ok(worker) => match worker.join() {
            Ok(code) => code,
            Err(_) => return ExitCode::FAILURE,
        },
        Err(e) => Err(Failure::from(format!("cannot start compiler thread: {e}"))),
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(failure) => {
            // A runtime trap carries its own `ae:` prefix (the exact
            // format the compiled binary's runtime prints); diagnostics get
            // the prefix here.
            if failure.message.starts_with("ae:") { eprintln!("{}", failure.message); }
            else { eprintln!("ae: {}", failure.message); }
            ExitCode::from(failure.code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_split_into_structured_parts() {
        let json = diagnostic_json("src/main.ae:3:14: unknown variable 'x'");
        assert_eq!(json, "{\"file\":\"src/main.ae\",\"line\":3,\"column\":14,\"message\":\"unknown variable 'x'\",\"byte_start\":null,\"byte_end\":null,\"code\":null,\"suggestions\":[],\"secondary\":[]}");
        // No file name (in-memory sources).
        let json = diagnostic_json("2:5: assertion failed");
        assert_eq!(json, "{\"file\":null,\"line\":2,\"column\":5,\"message\":\"assertion failed\",\"byte_start\":null,\"byte_end\":null,\"code\":null,\"suggestions\":[],\"secondary\":[]}");
    }

    #[test]
    fn non_location_messages_survive_whole() {
        // "program must define exactly one main function (found 0)" has a
        // colon but no numbers; a foreign message has no colon at all.
        let json = diagnostic_json("program must define exactly one main function (found 0)");
        assert!(json.contains("\"file\":null") && json.contains("\"line\":null"), "{json}");
        assert!(json.contains("(found 0)"), "{json}");
        let json = diagnostic_json("no colons at all");
        assert!(json.contains("\"message\":\"no colons at all\""), "{json}");
    }

    #[test]
    fn windows_paths_and_quotes_are_escaped() {
        // Backslashes (Windows paths), quotes and a non-ASCII name all pass
        // through the escaper unchanged in meaning.
        let json = diagnostic_json("D:\\用户\\trevv\\main.ae:1:1: cannot read \"input\": missing");
        assert_eq!(json,
            "{\"file\":\"D:\\\\用户\\\\trevv\\\\main.ae\",\"line\":1,\"column\":1,\"message\":\"cannot read \\\"input\\\": missing\",\"byte_start\":null,\"byte_end\":null,\"code\":null,\"suggestions\":[],\"secondary\":[]}");
    }
}
