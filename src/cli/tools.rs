use std::{env, ffi::OsString, fs, path::{Path, PathBuf}};

use ae_compiler::frontend;

use crate::{bindgen, migrate, package, release};

use super::dispatch::resolve_backend;
use super::{doc_render, doc_test, run_tests, Failure, USAGE};

pub(super) fn cmd_lsp() -> Result<u8, Failure> {
    // The stdio loop lives in `ae-lsp`; the diagnostics provider bridges the
    // `ae-compiler` front end so published diagnostics carry compiler codes
    // and full spans (plan §4.4's LSP cutover).
    let provider: ae_lsp::session::DiagnosticsProvider = std::sync::Arc::new(|text| {
        let diagnostic = match frontend::check_source_diagnostic(text) {
            Ok(()) => return Vec::new(),
            Err(diagnostic) => diagnostic,
        };
        let index = ae_lsp::LineIndex::new(text);
        let offsets = diagnostic.primary.map_or(0..0, |label| label.span.range);
        vec![ae_lsp::LspDiagnostic {
            range: ae_lsp::Range {
                start: index.offset_to_position(text, offsets.start),
                end: index.offset_to_position(text, offsets.end),
            },
            severity: 1,
            code: diagnostic.code,
            message: diagnostic.message,
        }]
    });
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    ae_lsp::serve_stdio_with_provider(&mut stdin.lock(), &mut stdout.lock(), Some(provider))
        .map_err(|e| Failure { code: 1, message: format!("lsp error: {e}") })?;
    Ok(0)
}

pub(super) fn cmd_version(args: &[OsString]) -> Result<u8, Failure> {
    if args.len() == 2 && args[1].to_str() == Some("--json") {
        println!(
            "{{\"name\":\"ae\",\"version\":\"{}\",\"target_os\":\"{}\",\"target_arch\":\"{}\"}}",
            env!("CARGO_PKG_VERSION"),
            env::consts::OS,
            env::consts::ARCH
        );
        return Ok(0);
    }
    if args.len() != 1 {
        return Err(Failure::usage(USAGE));
    }
    println!(
        "ae {} ({}, {})",
        env!("CARGO_PKG_VERSION"),
        if cfg!(windows) { "windows" } else { "unix" },
        if cfg!(target_arch = "x86_64") { "x86-64" } else { "other-arch" }
    );
    Ok(0)
}

pub(super) fn cmd_explain(args: &[OsString]) -> Result<u8, Failure> {
    if args.len() != 2 {
        return Err(Failure::usage(USAGE));
    }
    let code = args[1]
        .to_str()
        .ok_or(Failure::usage("error code must be UTF-8"))?
        .to_ascii_uppercase();
    match frontend::explain(&code) {
        Some(text) => {
            println!("{code}: {text}");
            Ok(0)
        }
        None => Err(Failure::usage(format!(
            "unknown error code '{code}'; run ae explain with a code from a diagnostic\n{USAGE}"
        ))),
    }
}

pub(super) fn cmd_doc(args: &[OsString]) -> Result<u8, Failure> {
    let mut test = false;
    let mut rest: Vec<&OsString> = Vec::new();
    for arg in args.iter().skip(1) {
        if arg.to_str() == Some("--test") {
            test = true;
        } else {
            rest.push(arg);
        }
    }
    if rest.len() > 1 {
        return Err(Failure::usage(USAGE));
    }
    let entry = match rest.first() {
        Some(input) => package::entry_path(Path::new(input))?,
        None => package::entry_path(&package::discover_manifest()?)?,
    };
    let source = fs::read_to_string(&entry.path)
        .map_err(|error| format!("{}: {error}", entry.path.display()))?;
    if test {
        doc_test(&entry.path, &source)
    } else {
        doc_render(&entry.path, &source)
    }
}

pub(super) fn cmd_test(args: &[OsString], offline: bool) -> Result<u8, Failure> {
    let mut use_interp = false;
    let mut has_pure = false;
    let mut has_legacy = false;
    let mut rest: Vec<&OsString> = Vec::new();
    for arg in args.iter().skip(1) {
        match arg.to_str() {
            Some("--interp") => use_interp = true,
            Some("--pure") => has_pure = true,
            Some("--legacy") => has_legacy = true,
            _ => rest.push(arg),
        }
    }
    if use_interp && has_pure {
        return Err(Failure::usage(format!(
            "cannot combine --pure and --interp\n{USAGE}"
        )));
    }
    if has_legacy {
        return Err(Failure::usage(format!(
            "the legacy backend has been removed\n{USAGE}"
        )));
    }
    if rest.len() > 2 {
        return Err(Failure::usage(USAGE));
    }
    // `ae test <filter>` inside a package: a single argument that names no
    // existing file or directory is a test-name filter, not an input path
    // (cargo-style), so the package's src/test.ae is still the suite.
    let (input, filter) = match rest.as_slice() {
        [] => (package::discover_manifest()?, None),
        [only] => {
            let candidate = PathBuf::from(only.as_os_str());
            if candidate.exists() {
                (candidate, None)
            } else {
                let filter = only
                    .to_str()
                    .ok_or(Failure::usage("test filter must be valid UTF-8"))?;
                (package::discover_manifest()?, Some(filter.to_owned()))
            }
        }
        [input, filter] => {
            let filter = filter
                .to_str()
                .ok_or(Failure::usage("test filter must be valid UTF-8"))?;
            (PathBuf::from(input.as_os_str()), Some(filter.to_owned()))
        }
        _ => return Err(Failure::usage(USAGE)),
    };
    let is_package = package::manifest_path(&input).is_some();
    let package::PackageEntry { mut path, imports, .. } = package::entry_path_with(
        &input,
        package::EntryOptions { offline, dev: true },
    )?;
    if is_package {
        path.set_file_name("test.ae");
        // A package without tests is not an error: `go test` prints "no test
        // files" and exits 0, and a fresh project should stay usable after a
        // user removes the scaffolded suite.
        if !path.try_exists().map_err(|error| format!("{}: {error}", path.display()))? {
            println!("no test files");
            return Ok(0);
        }
    }
    let backend = resolve_backend(has_pure, has_legacy)?;
    run_tests(&path, filter.as_deref(), use_interp, backend, &imports).map_err(Failure::from)
}

pub(super) fn cmd_release(args: &[OsString]) -> Result<u8, Failure> {
    // `ae release manifest <dir> -o <file>` / `ae release verify <manifest>
    // [dir]` (M8.2.02): the release manifest lists every artifact with its
    // SHA-256, and verification recomputes the hashes before a tool is
    // trusted. Signatures are the release pipeline's job: it signs this
    // manifest, whose own digest covers every listed hash.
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
            Ok(0)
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
            Ok(0)
        }
        other => Err(Failure::usage(format!(
            "unknown release subcommand '{other}'; expected manifest or verify"
        ))),
    }
}

pub(super) fn cmd_fix(args: &[OsString]) -> Result<u8, Failure> {
    let mut target_edition: Option<String> = None;
    let mut has_migrate = false;
    let mut file: Option<PathBuf> = None;
    let mut at = 1;
    while at < args.len() {
        let arg = args[at].to_str().unwrap_or("");
        if arg == "--migrate" {
            has_migrate = true;
            at += 1;
        } else if arg == "--edition" {
            let Some(val) = args.get(at + 1).and_then(|v| v.to_str()) else {
                return Err(Failure::usage("usage: ae fix --edition 2027 <file.ae|project>"));
            };
            target_edition = Some(val.to_owned());
            at += 2;
        } else if !arg.starts_with('-') && file.is_none() {
            file = Some(PathBuf::from(&args[at]));
            at += 1;
        } else {
            at += 1;
        }
    }

    if let Some(edition) = target_edition {
        if edition != "2027" {
            return Err(Failure::usage(format!(
                "unsupported target edition '{edition}' (supported: 2027)"
            )));
        }
        let Some(file) = file else {
            return Err(Failure::usage("usage: ae fix --edition 2027 <file.ae|project>"));
        };
        if file.is_dir() || file.file_name().is_some_and(|name| name == "ae.toml") {
            let (changed, total) = migrate::migrate_package_to_2027(&file)?;
            if changed == 0 {
                println!("no changes {} ({total} file(s), edition 2027)", file.display());
            } else {
                println!(
                    "migrated {changed} of {total} file(s) to edition 2027 in {}",
                    file.display()
                );
            }
            return Ok(0);
        }
        let text = fs::read_to_string(&file)
            .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        let (migrated, changed) = migrate::migrate_source_to_2027(&text)?;
        if changed {
            fs::write(&file, &migrated)
                .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
            println!("migrated {} to edition 2027", file.display());
        } else {
            println!("no changes {}", file.display());
        }
        return Ok(0);
    }

    if !has_migrate {
        return Err(Failure::usage(
            "usage: ae fix <--migrate|--edition 2027> <file.ae|project>",
        ));
    }
    let Some(file) = file else {
        return Err(Failure::usage("usage: ae fix --migrate <file.ae|project>"));
    };
    if file.is_dir() || file.file_name().is_some_and(|name| name == "ae.toml") {
        let (changed, total) = migrate::migrate_package(&file)?;
        if changed == 0 {
            println!("no changes {} ({total} file(s), edition 2026)", file.display());
        } else {
            println!(
                "migrated {changed} of {total} file(s) to edition 2026 in {}",
                file.display()
            );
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
    Ok(0)
}

pub(super) fn cmd_bindgen(args: &[OsString]) -> Result<u8, Failure> {
    // `ae bindgen <header.h> [-o <out.ae>]` (M7.1.01/M7.1.02): parse the
    // supported C header subset and emit AE declarations with layout facts.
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
    Ok(0)
}
