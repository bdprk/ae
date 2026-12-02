//! Pure CFG-based MIR lowering (P3.1 Slice 2).
//!
//! Lowers `ae-compiler`'s CFG (`cfg::build_cfg`) into `ae_mir::Body` with
//! zero AST `Statement` or `Expr` nodes retained. Short-circuit `&&` and `||`
//! expressions are lowered into explicit basic blocks and `SwitchInt` branches.

mod builder;
mod builtins;
mod expr;
mod place;
mod stmt;
mod types;

use std::path::Path;

use ae_mir::{Body, format_body, validate};

use self::builder::PureMirBuilder;
pub(super) use self::builder::lower_program_to_pure_mir;
use super::{PackageImports, loader};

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
        if let Err(errors) = ae_mir::borrowck::check_body(body) {
            let formatted = errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            return Err(format!("MIR borrow check failed for `{}`: {formatted}", body.name));
        }
    }
    Ok(bodies)
}

/// Compiles the AE program at `path` end-to-end through pure MIR optimization,
/// validation, borrow checking, and C11 code generation.
pub fn compile_path_pure_mir_to_c(
    path: &Path,
    config: &ae_codegen_c::EmitConfig,
) -> Result<String, String> {
    let bodies = compile_path_pure_mir_bodies(path)?;
    ae_codegen_c::emit_module_c(&bodies, config).map_err(|e| e.to_string())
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
    let bodies = lower_path_with_imports(path, imports)?;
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
