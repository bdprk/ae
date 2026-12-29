pub mod frontend;

fn checked_thir(file: &str, source: &str, edition: Option<&str>) -> Result<ae_typeck::ThirProgram, String> {
    let hir = ae_hir::body::lower_package_source(file, source, edition)?;
    ae_typeck::check_module(&hir)
}

/// Compile a self-contained source module through owned HIR and THIR.
/// Unsupported constructs return a diagnostic before any backend runs.
pub fn compile_owned_source(file: &str, source: &str, edition: Option<&str>) -> Result<Vec<ae_mir::Body>, String> {
    Ok(compile_owned_program(file, source, edition)?.bodies)
}

/// Preserve shared metadata and the post-optimization entry index for backends.
pub fn compile_owned_program(
    file: &str,
    source: &str,
    edition: Option<&str>,
) -> Result<ae_mir::MirProgram, String> {
    ae_mir::lower_thir(&checked_thir(file, source, edition)?)
}

/// Emit the standalone THIR stage without serializing randomized interner maps.
pub fn format_thir(file: &str, source: &str, edition: Option<&str>) -> Result<String, String> {
    dump_thir(checked_thir(file, source, edition)?)
}

pub fn format_thir_path_with_imports(
    path: &std::path::Path,
    imports: &ae_hir::PackageImports,
) -> Result<String, String> {
    dump_thir(checked_package(path, imports)?)
}

fn checked_package(
    path: &std::path::Path,
    imports: &ae_hir::PackageImports,
) -> Result<ae_typeck::ThirProgram, String> {
    let modules = ae_hir::resolver::imports::lower_package(path, imports)?;
    ae_typeck::check_package(&modules)
}

/// Compile a package with the same module graph and type checking as emit-thir.
pub fn compile_owned_path_with_imports(
    path: &std::path::Path,
    imports: &ae_hir::PackageImports,
) -> Result<ae_mir::MirProgram, String> {
    ae_mir::lower_thir(&checked_package(path, imports)?)
}

fn dump_thir(program: ae_typeck::ThirProgram) -> Result<String, String> {
    use std::fmt::Write;
    let mut out = String::new();
    for i in 0..program.ty_ctx.len() {
        let id = ae_ty::TyId(i as u32);
        let kind = program.ty_ctx.kind(id);
        writeln!(out, "{id:?} = {kind:?}").unwrap();
        if let ae_ty::OrthoTyKind::FnPtr(sig) = kind {
            let sig = program.ty_ctx.sig(sig);
            writeln!(out, "  {:?} -> {:?}", program.ty_ctx.list(sig.params), sig.ret).unwrap();
        }
    }
    for body in program.bodies {
        writeln!(out, "{body:#?}").unwrap();
    }
    Ok(out)
}

pub use ae_codegen_c;
pub use ae_layout;
pub use ae_mir;
pub use frontend::mir_pure::{
    compile_path_pure_mir_bodies, compile_path_pure_mir_bodies_with_imports,
    compile_path_pure_mir_to_c, compile_path_pure_mir_to_c_with_imports,
    compile_path_pure_mir_tracked_with_imports,
    format_pure_mir_path_with_imports, interpret_pure_mir_path_with_args, TrackedPureMir,
};
pub use frontend::{format_pure_mir_path, lower_path_to_pure_mir, RUNTIME_OBJECT_INTRINSICS, RuntimeIntrinsic};
pub use ae_syntax::fmt;
pub use ae_syntax::token_dump;
pub use ae_syntax::ast_dump::{ast_dump, expression_dump};
pub mod harness;
pub mod robustness;
pub mod sha256;

/// Builtin names that moved from the compiler surface to std modules
/// (M8.1.03). The diagnostic for an unknown call names the replacement module
/// and its removal policy; `ae fix --migrate` inserts the `use` header.
pub const MOVED_BUILTINS: &[(&str, &str)] = &[
    ("cancel_new", "std/std/sync/cancel.ae"),
    ("cancel_trigger", "std/std/sync/cancel.ae"),
    ("cancel_complete", "std/std/sync/cancel.ae"),
    ("cancel_is_set", "std/std/sync/cancel.ae"),
    ("timer_new", "std/std/task/timer.ae"),
    ("timer_ready", "std/std/task/timer.ae"),
    ("timer_cancel", "std/std/task/timer.ae"),
];

/// The std module that now hosts a moved builtin, if `name` is one.
#[must_use]
pub fn moved_builtin(name: &str) -> Option<(&'static str, &'static str)> {
    MOVED_BUILTINS.iter().copied().find(|(moved, _)| *moved == name)
}
