use super::*;

pub(in crate::frontend) fn program_borrowck_diagnostics(program: &Program) -> Result<Vec<ae_span::Diagnostic>, String> {
    let bodies = lower_program_to_pure_mir(program)?;
    Ok(diag::collect_borrowck_diagnostics(program, &bodies))
}

/// Lowers, optimizes, validates, and borrow-checks an already parsed program.
pub(in crate::frontend) fn compile_program_pure_mir_bodies(program: &Program) -> Result<Vec<Body>, String> {
    checked_program_bodies(program, ae_mir::OptimizationScope::Program).map_err(String::from)
}

pub(in crate::frontend) fn checked_program_bodies(
    program: &Program,
    scope: ae_mir::OptimizationScope,
) -> Result<Vec<Body>, loader::FrontendError> {
    let mut bodies = lower_program_to_pure_mir(program)?;
    ae_mir::optimize_and_check_with(&mut bodies, scope, |body, errors| {
        loader::FrontendError::Diagnostic(diag::borrowck_diagnostic(program, body, &errors[0]))
    })?;
    if let Some(diagnostic) = program.ctx.take_deferred_stmt_error() {
        return Err(loader::FrontendError::Diagnostic(diagnostic.clone()));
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
pub(in crate::frontend) fn compile_source_pure_mir_to_c(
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
pub(in crate::frontend) fn format_optimized_pure_mir_path_with_imports(
    path: &Path,
    imports: &PackageImports,
) -> Result<String, String> {
    let program = loader::load_program_with_imports(path, imports)?;
    let bodies = checked_program_bodies(&program, ae_mir::OptimizationScope::Function)?;
    Ok(format_bodies(&bodies))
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
    let bodies = compile_path_pure_mir_bodies_with_imports(path, imports)?;
    Ok(format_bodies(&bodies))
}

fn format_bodies(bodies: &[Body]) -> String {
    let mut out = String::new();
    for (idx, body) in bodies.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&format_body(body));
        out.push('\n');
    }
    out
}

pub(in crate::frontend) fn lower_path_with_imports(
    path: &Path,
    imports: &PackageImports,
) -> Result<Vec<Body>, String> {
    let program = loader::load_program_with_imports(path, imports)?;
    lower_program_to_pure_mir(&program)
}
