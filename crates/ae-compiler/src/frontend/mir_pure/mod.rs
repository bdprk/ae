//! Pure CFG-based MIR lowering (P3.1 Slice 2).
//!
//! Lowers `ae-compiler`'s CFG (`flow::build_cfg`) into `ae_mir::Body` with
//! zero AST `Statement` or `Expr` nodes retained. Short-circuit `&&` and `||`
//! expressions are lowered into explicit basic blocks and `SwitchInt` branches.

mod builder;
mod builtins;
mod diag;
mod expr;
mod interp;
mod place;
mod stmt;
mod types;

pub use interp::interpret_pure_mir_path_with_args;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use ae_mir::{Body, format_body, validate};

use self::builder::PureMirBuilder;
pub(super) use self::builder::lower_program_to_pure_mir;
use super::{CompileContext, PackageImports, Program, SourceUnit, loader};

/// Compiled pure-MIR bodies together with the source units read to build them.
pub struct TrackedPureMir {
    pub bodies: Vec<Body>,
    pub units: Vec<SourceUnit>,
}

/// Lowers every function in the AE program at `path` into validated `ae_mir::Body` graphs.
pub fn lower_path_to_pure_mir(path: &Path) -> Result<Vec<Body>, String> {
    lower_path_with_imports(path, &PackageImports::new())
}

/// Lowers, optimizes, validates, and borrow-checks every function in the AE program at `path`.
pub fn compile_path_pure_mir_bodies(path: &Path) -> Result<Vec<Body>, String> {
    compile_path_pure_mir_bodies_with_imports(path, &PackageImports::new())
}

/// [`compile_path_pure_mir_bodies`] with a package import map: the same checks
/// over a program that may import other files.
pub fn compile_path_pure_mir_bodies_with_imports(
    path: &Path,
    imports: &PackageImports,
) -> Result<Vec<Body>, String> {
    let program = loader::load_program_with_imports(path, imports)?;
    let mut bodies = lower_program_to_pure_mir(&program)?;
    optimize_and_check_program_bodies(&mut bodies, Some(&program))?;
    Ok(bodies)
}

/// [`compile_path_pure_mir_bodies_with_imports`] returning the loaded source
/// units alongside the compiled bodies for lockfile and frontend-cache checks.
pub fn compile_path_pure_mir_tracked_with_imports(
    path: &Path,
    imports: &PackageImports,
) -> Result<TrackedPureMir, String> {
    let (program, units) = loader::load_with_units_and_imports(path, imports).map_err(String::from)?;
    let mut bodies = lower_program_to_pure_mir(&program)?;
    optimize_and_check_program_bodies(&mut bodies, Some(&program))?;
    Ok(TrackedPureMir { bodies, units })
}

pub(super) fn optimize_and_check_program_bodies(
    bodies: &mut Vec<Body>,
    program: Option<&Program>,
) -> Result<(), String> {
    for body in bodies.iter() {
        if let Err(errors) = ae_mir::borrowck::check_body(body) {
            if let Some(program) = program {
                return Err(diag::borrowck_diagnostic(program, body, &errors[0]).to_string());
            }
            let formatted = errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            return Err(format!("MIR borrow check failed for `{}`: {formatted}", body.name));
        }
    }

    for body in bodies.iter_mut() {
        ae_mir::opt::optimize_body(body);
    }

    if bodies.len() > 1 {
        let unique_names: BTreeSet<&str> = bodies.iter().map(|b| b.name.as_str()).collect();
        if unique_names.len() == bodies.len() {
            let order: Vec<String> = bodies.iter().map(|b| b.name.clone()).collect();
            let mut body_map = BTreeMap::new();
            for body in bodies.drain(..) {
                body_map.insert(body.name.clone(), body);
            }
            let inline_stats = ae_mir::opt::inline_small_leaf_functions(&mut body_map);
            if inline_stats.calls_inlined > 0 {
                for body in body_map.values_mut() {
                    ae_mir::opt::optimize_body(body);
                }
            }
            if body_map.contains_key("main") {
                let roots: Vec<String> = body_map
                    .iter()
                    .filter(|(name, body)| name.as_str() == "main" || body.exposure.is_some())
                    .map(|(name, _)| name.clone())
                    .collect();
                let root_refs: Vec<&str> = roots.iter().map(String::as_str).collect();
                ae_mir::opt::prune_unreachable_functions(&mut body_map, &root_refs);
            }
            for name in order {
                if let Some(body) = body_map.remove(&name) {
                    bodies.push(body);
                }
            }
        }
    }

    for body in bodies.iter() {
        if let Err(errors) = validate(body) {
            let formatted = errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            return Err(format!("MIR validation failed for `{}`: {formatted}", body.name));
        }
        if let Err(errors) = ae_mir::borrowck::check_body(body) {
            if let Some(program) = program {
                return Err(diag::borrowck_diagnostic(program, body, &errors[0]).to_string());
            }
            let formatted = errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            return Err(format!("MIR borrow check failed for `{}`: {formatted}", body.name));
        }
    }
    Ok(())
}

pub(super) fn program_borrowck_diagnostics(program: &Program) -> Result<Vec<ae_span::Diagnostic>, String> {
    let bodies = lower_program_to_pure_mir(program)?;
    Ok(diag::collect_borrowck_diagnostics(program, &bodies))
}

/// Lowers, optimizes, validates, and borrow-checks an already parsed program.
pub(super) fn compile_program_pure_mir_bodies(program: &Program) -> Result<Vec<Body>, String> {
    let mut bodies = lower_program_to_pure_mir(program)?;
    optimize_and_check_program_bodies(&mut bodies, Some(program))?;
    if let Some(diagnostic) = program.ctx.take_deferred_stmt_error() {
        return Err(diagnostic.to_string());
    }
    Ok(bodies)
}

/// Compiles the AE program at `path` end-to-end through pure MIR optimization,
/// validation, borrow checking, and C11 code generation.
pub fn compile_path_pure_mir_to_c(
    path: &Path,
    config: &ae_codegen_c::EmitConfig,
) -> Result<String, String> {
    compile_path_pure_mir_to_c_with_imports(path, &PackageImports::new(), config)
}

/// [`compile_path_pure_mir_to_c`] with a package import map.
pub fn compile_path_pure_mir_to_c_with_imports(
    path: &Path,
    imports: &PackageImports,
    config: &ae_codegen_c::EmitConfig,
) -> Result<String, String> {
    let bodies = compile_path_pure_mir_bodies_with_imports(path, imports)?;
    ae_codegen_c::emit_module_c(&bodies, config).map_err(|e| e.to_string())
}

/// Compiles in-memory source through the same pure MIR C pipeline.
pub(super) fn compile_source_pure_mir_to_c(
    program: &Program,
) -> Result<(String, CompileContext), String> {
    let bodies = compile_program_pure_mir_bodies(program)?;
    let config = ae_codegen_c::EmitConfig {
        target: ae_layout::TargetSpec::host(),
        emit_main_wrapper: true,
    };
    let c = ae_codegen_c::emit_module_c(&bodies, &config).map_err(|e| e.to_string())?;
    Ok((c, program.ctx.clone()))
}

/// Formats per-function optimized MIR. Interprocedural inlining is left to
/// the C backend, so `emit-mir` still prints every source function.
pub(super) fn format_optimized_pure_mir_path_with_imports(
    path: &Path,
    imports: &PackageImports,
) -> Result<String, String> {
    let mut bodies = lower_path_with_imports(path, imports)?;
    for body in &mut bodies {
        ae_mir::opt::optimize_body(body);
        if let Err(errors) = validate(body) {
            let formatted = errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            return Err(format!("MIR validation failed for `{}`: {formatted}", body.name));
        }
    }
    let mut out = String::new();
    for (idx, body) in bodies.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&format_body(body));
        out.push('\n');
    }
    Ok(out)
}

/// Lowers and deterministically formats every function in the AE program at `path`.
pub fn format_pure_mir_path(path: &Path) -> Result<String, String> {
    format_pure_mir_path_with_imports(path, &PackageImports::new())
}

/// [`format_pure_mir_path`] with a package import map.
pub fn format_pure_mir_path_with_imports(
    path: &Path,
    imports: &PackageImports,
) -> Result<String, String> {
    let program = loader::load_program_with_imports(path, imports)?;
    let mut bodies = lower_program_to_pure_mir(&program)?;
    optimize_and_check_program_bodies(&mut bodies, Some(&program))?;
    let mut out = String::new();
    for (idx, body) in bodies.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&format_body(body));
        out.push('\n');
    }
    Ok(out)
}

pub(super) fn lower_path_with_imports(
    path: &Path,
    imports: &PackageImports,
) -> Result<Vec<Body>, String> {
    let program = loader::load_program_with_imports(path, imports)?;
    lower_program_to_pure_mir(&program)
}
