use std::{env, ffi::OsString, fs, io::Write, path::{Path, PathBuf}, process::Command, time::Instant};

use ae_compiler::frontend;

use crate::cache::cache_root;
use crate::{frontend_cache, package};

use super::{build_c, locate_message, timings_enabled, TempDir};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Backend {
    Legacy,
    Pure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Profile {
    Debug,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArtifactKind {
    Executable,
    Shared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BuildTarget {
    Native,
    Wasm32,
    Wasm32Wasi,
}

pub(crate) struct RunRequest<'a> {
    pub(crate) cmd: &'a str,
    pub(crate) input: &'a Path,
    pub(crate) output: Option<PathBuf>,
    pub(crate) program_args: &'a [OsString],
    pub(crate) profile: Profile,
    pub(crate) backend: Backend,
    pub(crate) artifact: ArtifactKind,
    pub(crate) import_key: &'a str,
    pub(crate) imports: &'a frontend::PackageImports,
    pub(crate) lock: Option<package::PackageLock>,
}

fn write_new_artifact(output: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut dest = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|e| {
            format!(
                "cannot create {} (existing files are not overwritten): {e}",
                output.display()
            )
        })?;
    if let Err(e) = dest.write_all(bytes) {
        drop(dest);
        let _ = fs::remove_file(output);
        return Err(format!("writing {}: {e}", output.display()));
    }
    Ok(())
}

pub(crate) fn run_source(request: RunRequest<'_>) -> Result<u8, String> {
    run_source_with_target(request, BuildTarget::Native)
}

pub(super) fn run_source_with_target(
    request: RunRequest<'_>,
    target: BuildTarget,
) -> Result<u8, String> {
    let RunRequest {
        cmd,
        input,
        output,
        program_args,
        profile,
        backend,
        artifact,
        import_key,
        imports,
        lock,
    } = request;
    let release = profile == Profile::Release;
    let pure = backend == Backend::Pure;
    let shared = artifact == ArtifactKind::Shared;
    let started = Instant::now();
    if cmd == "emit-ast" {
        // The shared syntax tree (M7.2.02): the reference an AE parser is
        // compared against. A parse error prints one `error @ start..end:
        // message` line and exits 1, so both sides can be compared on error
        // recovery as well as on the tree.
        let source = fs::read_to_string(input)
            .map_err(|e| format!("cannot read {}: {e}", input.display()))?;
        let name = input.display().to_string();
        match ae_syntax::ast_dump::ast_dump(&name, &source) {
            Ok(dump) => {
                print!("{dump}");
                return Ok(0);
            }
            Err(error) => {
                println!("{error}");
                return Ok(1);
            }
        }
    }
    if cmd == "emit-tokens" {
        // The Rust lexer's token stream (M7.2.01): the reference an AE lexer
        // is compared against. A lexical error fails like `check` would.
        let source = fs::read_to_string(input)
            .map_err(|e| format!("cannot read {}: {e}", input.display()))?;
        let dump = ae_compiler::token_dump(&source)
            .map_err(|e| format!("{}: {e}", input.display()))?;
        print!("{dump}");
        return Ok(0);
    }
    if cmd == "emit-resolve" {
        // The resolution dump is its own pipeline stage over the shared
        // grammar (ADR-0224 R3b): it never touches the frontend or its
        // cache, so a fresh pass is the only honest source. Single-file
        // resolution for now — `use` headers are listed, not followed.
        // `use` headers are followed (transitively, cycle-guarded): the
        // imports' `pub` items become visible, so a program's names resolve
        // the way the compiler sees them.
        let (module, resolution) = ae_resolve::load_and_resolve(input).map_err(|e| format!("{}: {e}", input.display()))?;
        print!("{}", ae_resolve::dump(&module, &resolution));
        return Ok(0);
    }
    if cmd == "emit-types" {
        // The type facts are the resolver's own stage output (P1.2): a
        // deterministic dump of signatures, spellings, local shapes and
        // checked scalar results, pinned by tests/types snapshots.
        let (module, resolution) = ae_resolve::load_and_resolve(input).map_err(|e| format!("{}: {e}", input.display()))?;
        print!("{}", ae_resolve::dump_types::dump(&module, &resolution));
        return Ok(0);
    }
    if cmd == "emit-hir" {
        // The HIR view is built from the shared syntax tree plus the
        // resolver's def ids and parsed closure bodies (P1.3 slice 1).
        let (module, resolution) = ae_resolve::load_and_resolve(input).map_err(|e| format!("{}: {e}", input.display()))?;
        let hir = ae_hir::build(&module, Some(&resolution));
        print!("{}", ae_hir::dump::dump(&hir));
        return Ok(0);
    }
    if cmd == "emit-pure-c" {
        // The pure-MIR C pipeline (ADR-0237): lower -> optimize -> validate ->
        // borrow-check -> C11. Relative imports are followed and package
        // imports are resolved through the same map the frontend uses.
        let config = ae_compiler::ae_codegen_c::EmitConfig {
            target: ae_compiler::ae_layout::TargetSpec::host(),
            // Like `emit-c`, the output is a runnable translation unit.
            emit_main_wrapper: true,
        };
        let bodies = ae_compiler::compile_path_pure_mir_bodies_with_imports(input, imports)
            .map_err(|e| locate_message(input, &e))?;
        let c = ae_compiler::ae_codegen_c::emit_module_c(&bodies, &config)
            .map_err(|e| format!("{e}"))?;
        print!("{c}");
        return Ok(0);
    }
    if cmd == "emit-pure-mir" {
        // The pure pipeline's own graph, before any backend: the same lowering
        // the C backend consumes, so a backend bug can be told apart from a
        // lowering bug.
        let text = ae_compiler::format_pure_mir_path_with_imports(input, imports)
            .map_err(|e| locate_message(input, &e))?;
        print!("{text}");
        return Ok(0);
    }
    if cmd == "emit-wat" {
        let bodies = ae_compiler::compile_path_pure_mir_bodies_with_imports(input, imports)
            .map_err(|e| locate_message(input, &e))?;
        let options = ae_codegen_wasm::WasmEmitOptions {
            export_memory: true,
            wasi_start: target == BuildTarget::Wasm32Wasi,
        };
        let wat = ae_codegen_wasm::emit_wat_with_options(&bodies, options)
            .map_err(|e| format!("{e}"))?;
        print!("{wat}");
        return Ok(0);
    }
    if cmd == "emit-mir" {
        let mir = frontend::mir_path_with_imports(input, imports)?;
        print!("{mir}");
        return Ok(0);
    }
    if cmd == "emit-cfg" {
        let graph = frontend::cfg_path_with_imports(input, imports)?;
        print!("{graph}");
        return Ok(0);
    }
    if cmd == "emit-tree" {
        // The tree always comes from a fresh frontend pass: like `emit-c`,
        // its output IS the frontend's answer, so the reuse cache never
        // stands in for it.
        let tree = frontend::tree_path_with_imports(input, imports)?;
        print!("{tree}");
        return Ok(0);
    }
    if cmd == "check" {
        frontend::check_path_with_imports(input, imports)?;
        if timings_enabled() {
            eprintln!("ae timing: frontend_ms={:.3}", started.elapsed().as_secs_f64() * 1000.0);
        }
        return Ok(0);
    }
    if cmd == "build" && matches!(target, BuildTarget::Wasm32 | BuildTarget::Wasm32Wasi) {
        let output = output.ok_or_else(|| "build requires an output path (-o <output>)".to_owned())?;
        let tracked = ae_compiler::compile_path_pure_mir_tracked_with_imports(input, imports)
            .map_err(|e| locate_message(input, &e))?;
        if let Some(lock) = &lock {
            lock.verify(&tracked.units)?;
        }
        let options = ae_codegen_wasm::WasmEmitOptions {
            export_memory: true,
            wasi_start: target == BuildTarget::Wasm32Wasi,
        };
        let wasm = ae_codegen_wasm::emit_wasm_with_options(&tracked.bodies, options)
            .map_err(|e| format!("{e}"))?;
        ae_codegen_wasm::validate_wasm_binary(&wasm)
            .map_err(|e| format!("wasm structural validation failed: {e}"))?;
        write_new_artifact(&output, &wasm)?;
        if timings_enabled() {
            let target_name = match target {
                BuildTarget::Wasm32 => "wasm32",
                BuildTarget::Wasm32Wasi => "wasm32-wasi",
                BuildTarget::Native => unreachable!(),
            };
            eprintln!("ae backend: pure MIR -> {target_name}");
            eprintln!("ae timing: frontend_and_codegen_ms={:.3}", started.elapsed().as_secs_f64() * 1000.0);
        }
        return Ok(0);
    }
    // `build` and `run` only need the C; if no source byte moved since the
    // previous build, the frontend work is skipped entirely. `emit-c` and
    // `check` always run the frontend, because their output *is* the
    // frontend's answer.
    let cacheable = matches!(cmd, "build" | "run");
    let backend_name = match (backend, artifact) {
        (Backend::Legacy, _) => "legacy",
        (Backend::Pure, ArtifactKind::Shared) => "pure-shared",
        (Backend::Pure, ArtifactKind::Executable) => "pure",
    };
    let c = match if cacheable {
        frontend_cache::lookup(&cache_root(), backend_name, input, import_key)
    } else {
        None
    } {
        Some(hit) => {
            if let Some(lock) = &lock { lock.verify(&hit.units)?; }
            if timings_enabled() {
                eprintln!("ae frontend-cache: hit (key {})", hit.key);
                eprintln!("ae timing: frontend_and_codegen_ms=0.000 (frontend cache hit)");
            }
            hit.c
        }
        None if pure => {
            // The pure-MIR C pipeline (ADR-0237): lower -> optimize -> validate
            // -> borrow-check -> C11. Relative imports are followed; package
            // imports are resolved through the same map the frontend uses.
            let config = ae_compiler::ae_codegen_c::EmitConfig {
                target: ae_compiler::ae_layout::TargetSpec::host(),
                emit_main_wrapper: !shared,
            };
            let tracked = ae_compiler::compile_path_pure_mir_tracked_with_imports(input, imports)?;
            if let Some(lock) = &lock { lock.verify(&tracked.units)?; }
            let c = ae_compiler::ae_codegen_c::emit_module_c(&tracked.bodies, &config)
                .map_err(|e| format!("{e}"))?;
            let key = frontend_cache::store_units(
                &cache_root(),
                backend_name,
                input,
                import_key,
                &tracked.units,
                &c,
            );
            if timings_enabled() {
                eprintln!("ae backend: pure MIR -> C11");
                if cacheable {
                    eprintln!("ae frontend-cache: miss (key {})", key.unwrap_or_else(|| "not stored".into()));
                } else {
                    eprintln!("ae frontend-cache: bypassed (this command always compiles)");
                }
                eprintln!("ae timing: frontend_and_codegen_ms={:.3}", started.elapsed().as_secs_f64() * 1000.0);
            }
            c
        }
        None => {
            let tracked = frontend::compile_path_tracked_with_imports(input, imports)?;
            if let Some(lock) = &lock { lock.verify(&tracked.units)?; }
            let c = format!("{}{}", tracked.runtime, tracked.user);
            let key = frontend_cache::store_c(&cache_root(), backend_name, input, import_key, &tracked, &c);
            if timings_enabled() {
                if cacheable {
                    eprintln!("ae frontend-cache: miss (key {})", key.unwrap_or_else(|| "not stored".into()));
                } else {
                    eprintln!("ae frontend-cache: bypassed (this command always compiles)");
                }
                eprintln!("ae timing: frontend_and_codegen_ms={:.3}", started.elapsed().as_secs_f64() * 1000.0);
            }
            c
        }
    };
    match cmd {
        "emit-c" => { print!("{c}"); Ok(0) },
        "run" => {
            let dir = TempDir::create(&env::temp_dir())?;
            let exe = build_c(&c, &dir.0, release, true, false, None)?;
            let status = Command::new(&exe).args(program_args).status().map_err(|e| format!("cannot start program: {e}"))?;
            Ok(status.code().and_then(|n| u8::try_from(n).ok()).unwrap_or(1))
        }
        "build" => {
            let output = output.ok_or_else(|| "build requires an output path (-o <output>)".to_owned())?;
            // A build never overwrites user files, including the input. The final copy uses
            // create_new as a second check so an intervening file is not overwritten either.
            let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let dir = TempDir::create(parent)?;
            let artifact = output.file_name().and_then(|name| name.to_str());
            let exe = build_c(&c, &dir.0, release, true, shared, artifact)?;
            let mut src = fs::File::open(&exe).map_err(|e| format!("opening generated executable: {e}"))?;
            let mut dest = fs::OpenOptions::new().write(true).create_new(true).open(&output)
                .map_err(|e| format!("cannot create {} (existing files are not overwritten): {e}", output.display()))?;
            if let Err(e) = std::io::copy(&mut src, &mut dest) {
                drop(dest); let _ = fs::remove_file(&output);
                return Err(format!("writing {}: {e}", output.display()));
            }
            drop(dest);
            #[cfg(unix)] {
                use std::os::unix::fs::PermissionsExt;
                if let Err(e) = fs::set_permissions(&output, fs::Permissions::from_mode(0o755)) {
                    let _ = fs::remove_file(&output);
                    return Err(format!("setting executable permissions on {}: {e}", output.display()));
                }
            }
            Ok(0)
        }
        _ => unreachable!(),
    }

}
