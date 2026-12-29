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
    optimize_and_check_program_bodies(&mut bodies, &program)?;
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
    optimize_and_check_program_bodies(&mut bodies, &program)?;
    Ok(TrackedPureMir { bodies, units })
}

pub(super) fn optimize_and_check_program_bodies(
    bodies: &mut Vec<Body>,
    program: &Program,
) -> Result<(), String> {
    ae_mir::optimize_and_check(bodies, |body, errors| {
        diag::borrowck_diagnostic(program, body, &errors[0]).to_string()
    })
}

mod pipeline;
pub use pipeline::*;
/// Compatibility entry point for callers consuming individual bodies.
pub fn lower_thir(program: &ae_typeck::ThirProgram) -> Result<Vec<Body>, String> {
    Ok(ae_mir::lower_thir(program)?.bodies)
}
