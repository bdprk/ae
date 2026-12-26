pub mod frontend;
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
pub mod lsp;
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
