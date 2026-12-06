#![allow(clippy::result_large_err)]

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
pub(crate) use ae_ty::Type;
pub(crate) use ae_ty::{FloatTy, IntTy};
mod parser;
mod edition;
pub use edition::Edition;
mod route_marks;
mod route_body_expr;
mod route_body_stmt;
mod lower_scan;
mod lower_body;
mod lower_stmt;
mod lower_loop;
mod lower_expr;
mod lower_builtin;
pub use lower_builtin::{RUNTIME_OBJECT_INTRINSICS, RuntimeIntrinsic};
mod lower_builtin_io;
mod lower_builtin_stmt;
mod lower_call;
mod lower_check;
mod lower_shared;
mod lower_match;
#[cfg(test)]
mod parser_tests;
mod closures;
mod tree;
mod cfg;
mod movewalk;
mod borrowscope;
mod drops;
mod mir;
pub mod mir_pure;
pub use mir_pure::{format_pure_mir_path, lower_path_to_pure_mir};
pub mod interp;
mod expression;
mod types;
mod declarations;
pub use loader::{PackageImports, check_path, check_path_with_imports, check_path_diagnostic, check_path_diagnostic_with_imports, describe_path, FrontendDiagnostic, FrontendError, SourceUnit};
mod loader;
use loader::{load_program, load_program_with_imports, parse_source};
mod capability_audit;
use capability_audit::audit_generic_fn;
mod generic_trait_check;
use generic_trait_check::check_generic_fn_trait_methods;
mod codegen;
mod codegen_mir;
mod c_output;
pub(crate) use ae_syntax::{Kind, Token, lex};
#[allow(unused_imports)]
use codegen::*;
use c_output::*;



pub(super) const PRELUDE_I64_VEC_ELEM_ID: usize = 0;
pub(super) const PRELUDE_STR_VEC_ELEM_ID: usize = 1;
pub(super) const PRELUDE_F64_VEC_ELEM_ID: usize = 2;
pub(super) const PRELUDE_I64_MAP_ID: usize = 0;
pub(super) const PRELUDE_F64_MAP_ID: usize = 1;
pub(super) const PRELUDE_I64_ARRAY_ELEM_ID: usize = 0;

mod context;
mod prelude;

pub use context::CompileContext;
pub(crate) use context::TypeDisplay;
use prelude::{
    MATH_FNS, MAX_ENUM_TYPES, MAX_STRUCT_TYPES, PRELUDE, PRELUDE_STRUCT_COUNT, RESERVED,
    prelude_enums, prelude_generics, prelude_payload_structs, prelude_result_families,
};

mod typed_tree;
pub(in crate::frontend) use typed_tree::*;

struct Parser<'a> { file: String, source: &'a str, tokens: Rc<Vec<Token>>, shared_source: Rc<str>, pos: usize, names: HashMap<String, (usize, bool, Type)>, binding_ranges: HashMap<usize, std::ops::Range<usize>>, capture_origins: HashMap<usize, usize>, resolved_expressions: Rc<OnceCell<ResolvedExpressions>>, next_var: usize, expression_depth: usize, expression_nodes: usize, block_depth: usize, loop_depth: usize, loop_scopes: Vec<usize>, loop_labels: Vec<Option<usize>>, next_label: usize, unsafe_depth: usize, functions: &'a mut SharedFunctions, structs: &'a mut Vec<StructDef>, struct_names: &'a mut HashMap<String, usize>, enums: &'a mut Vec<EnumDef>, enum_names: &'a mut HashMap<String, usize>, generics: &'a mut Generics, ctx: &'a mut CompileContext, id_order: Vec<usize>, in_main: bool, return_type: Type, moved: std::collections::HashSet<usize>, partial_moves: PartialMoves, field_move_probe: bool, borrows: Vec<(usize, usize, BorrowKind)>, deferred_write_conflicts: Vec<(usize, usize, String, &'static str, Option<String>)>, deferred_borrow_spawns: Vec<(usize, Vec<usize>, usize)>, call_borrows: Vec<(usize, usize)>, mut_borrows: Vec<(usize, usize)>, scopes: Vec<Vec<(usize, Type)>>, owned_params: Vec<(usize, Type)>, subst: HashMap<String, Type>, trait_bounds: HashMap<String, Vec<usize>>, receiver: Option<Type>, impl_self: Option<Type>, inherent_impl: bool, shadow_ok: bool, impl_fn_id: Option<usize>, fn_once_type_params: std::collections::HashSet<String>, fn_once_slots: std::collections::HashSet<usize>, pending: Vec<Function> }
impl Parser<'_> {
    pub(super) fn is_owned(&self, ty: Type) -> bool {
        is_owned_type(ty, self.structs, self.enums)
    }
}
#[derive(Debug, Default)]
struct Program { files: Vec<Vec<Function>>, structs: Vec<StructDef>, enums: Vec<EnumDef>, ctx: CompileContext }

#[allow(clippy::too_many_arguments)]
fn make_parser<'a>(file: &str, source: &'a str, tokens: Rc<Vec<Token>>, functions: &'a mut SharedFunctions, structs: &'a mut Vec<StructDef>, struct_names: &'a mut HashMap<String, usize>, enums: &'a mut Vec<EnumDef>, enum_names: &'a mut HashMap<String, usize>, generics: &'a mut Generics, ctx: &'a mut CompileContext) -> Parser<'a> {
    Parser { file: file.to_owned(), source, tokens, shared_source: Rc::from(source), pos: 0, names: HashMap::new(), binding_ranges: HashMap::new(), capture_origins: HashMap::new(), resolved_expressions: Rc::default(), next_var: 0, expression_depth: 0, expression_nodes: 0, block_depth: 0, loop_depth: 0, loop_scopes: Vec::new(), loop_labels: Vec::new(), next_label: 0, unsafe_depth: 0, functions, structs, struct_names, enums, enum_names, generics, ctx, id_order: Vec::new(), in_main: false, return_type: Type::Int(IntTy::I64), moved: std::collections::HashSet::new(), partial_moves: PartialMoves::default(), field_move_probe: false, borrows: Vec::new(), deferred_write_conflicts: Vec::new(), deferred_borrow_spawns: Vec::new(), call_borrows: Vec::new(), mut_borrows: Vec::new(), scopes: Vec::new(), owned_params: Vec::new(), subst: HashMap::new(), trait_bounds: HashMap::new(), receiver: None, impl_self: None, inherent_impl: false, shadow_ok: false, impl_fn_id: None, fn_once_type_params: std::collections::HashSet::new(), fn_once_slots: std::collections::HashSet::new(), pending: Vec::new() }
}

#[allow(dead_code)] // exercised by in-memory unit tests
pub fn check(source: &str) -> Result<(), String> {
    check_source_diagnostic(source).map_err(|diagnostic| diagnostic.to_string())
}

pub(crate) fn check_source_diagnostic(source: &str) -> Result<(), FrontendDiagnostic> {
    // The front end recurses over nesting (expressions, blocks, generic
    // instances, trait resolution). A pathological input — a malformed
    // generic body whose enclosing function still parses to a complete
    // `main`, for instance — can drive that depth past a 2 MB thread's
    // stack, which aborts the process instead of producing a diagnostic.
    // A dedicated large stack keeps every malformed input a diagnostic;
    // the structural fix (an explicit depth limit at the HIR cutover)
    // belongs to phase P1.
    const FRONTEND_STACK: usize = 16 * 1024 * 1024;
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(FRONTEND_STACK)
            .spawn_scoped(scope, || check_source_here(source))
            .expect("spawn the front-end worker")
            .join()
            .expect("the front-end worker returns a diagnostic, never a panic")
    })
}

fn check_source_here(source: &str) -> Result<(), FrontendDiagnostic> {
    let mut shared: SharedFunctions = HashMap::new();
    let mut structs: Vec<StructDef> = prelude_payload_structs();
    let mut struct_names: HashMap<String, usize> = HashMap::new();
    // Prelude result types are registered first, so their ids are stable.
    let (mut enums, mut enum_names) = prelude_enums();
    let mut generics = prelude_generics();
    let mut ctx = CompileContext::new();
    types::seed_preset_result_instantiations(&mut generics, &enum_names, &ctx);
    let mut next_id = 0usize;
    parse_source("", source, &mut shared, &mut structs, &mut struct_names, &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id).map(|_| ())
}
#[allow(dead_code)] // exercised by in-memory unit tests
pub fn compile(source: &str) -> Result<String, String> {
    compile_with_context(source).map(|(c, _)| c)
}

pub fn compile_with_context(source: &str) -> Result<(String, CompileContext), String> {
    let mut shared: SharedFunctions = HashMap::new();
    let mut structs: Vec<StructDef> = prelude_payload_structs();
    let mut struct_names: HashMap<String, usize> = HashMap::new();
    // Prelude result types are registered first, so their ids are stable.
    let (mut enums, mut enum_names) = prelude_enums();
    let mut generics = prelude_generics();
    let mut ctx = CompileContext::new();
    types::seed_preset_result_instantiations(&mut generics, &enum_names, &ctx);
    let mut next_id = 0usize;
    let functions = parse_source("", source, &mut shared, &mut structs, &mut struct_names, &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id).map_err(|diagnostic| diagnostic.to_string())?;
    let mut program = Program { files: vec![functions], structs, enums, ctx };
    let generated = emit_program(&mut program)?;
    Ok((generated.full, program.ctx))
}
/// One-paragraph explanation for each stable diagnostic code, shared by
/// `ae explain` and any editor that wants the text without the compiler.
/// Wrong code means the catalog must be updated, never that the code is reused.
pub fn explain(code: &str) -> Option<&'static str> {
    Some(match code {
        "E0001" => "The source contains a byte that starts no token the lexer knows. Check for a stray symbol, a brace from another language, or a character that needs to be inside a string.",
        "E0002" => "A string literal uses an escape the language does not define. The supported escapes are \\n, \\t, \\r, \\\\, and \\\".",
        "E0003" => "A string literal is not closed before the end of the file. Add the missing quote.",
        "E0004" => "A string literal contains a raw newline or NUL byte. Write \\n instead of a literal line break.",
        "E0005" => "An integer literal does not fit in i64. Use a smaller constant or compute the value at run time.",
        "E0006" => "A float literal does not parse as a finite decimal number. Check the digits and the exponent.",
        "E0007" => "A float literal overflows to infinity. The value cannot be represented as an f64 constant.",
        "E0008" => "A nonzero float literal is too small and would round to zero. Use a larger magnitude or a different unit.",
        "E0101" => "A name is used that no binding in scope declares. Check the spelling and that the declaration is in an enclosing block, or before this use.",
        "E0102" => "A value is used, borrowed, or assigned after ownership of it moved elsewhere. Clone or rebuild the value, or restructure the code so the moved value is not needed afterwards.",
        "E0103" => "A binding declared with let is assigned or modified. Declare it with var if it is meant to change; parameters are also immutable.",
        "E0104" => "Two bindings with the same name exist in one scope. Rename one of them; inner blocks may shadow, but a scope cannot bind a name twice.",
        "E0010" => "The parser expected a specific token and found another. The message names both; usually a missing or extra bracket, comma, or semicolon earlier in the line is the real cause.",
        "E0011" => "An expression was required but the parser found something that cannot start one. Check for a missing operand, a doubled operator, or a statement written where a value belongs.",
        "E0201" => "An index expression is not i64. Array and vector indices must be integers; convert an f64 with to_i64 instead of relying on truncation.",
        "E0202" => "Comparison operands do not form one comparable pair. Both sides must be i64, both f64, or both string or string view, and only == and != accept strings.",
        "E0203" => "An arithmetic operator received an operand that is neither i64 nor f64 (unary minus is the same rule). Arithmetic never converts implicitly; use to_f64 or to_i64 explicitly.",
        "E0204" => "A return expression's type differs from the declared return type. Return position has no implicit conversions.",
        "E0205" => "A condition is not boolean. if, while and assert require a bool; comparisons produce bool, integers and strings do not.",
        "E0206" => "print does not accept this type. Print scalars, strings, string views, or a value with a Display impl; containers must be formatted element by element.",
        "E0207" => "The named function or method is not declared. Check the spelling and that the declaration is in scope or in the imported module.",
        "E0700" => "A raw pointer is dereferenced or written outside an unsafe block. Wrap the operation in unsafe and document the invariant that makes it sound.",
        "E0701" => "An unsafe fn or a declared extern is called outside an unsafe block. Wrap the call in unsafe; the caller takes responsibility for the function's preconditions.",
        "E0704" => "An unsafe fn has no doc comment above it. Write a /// comment naming what the caller must guarantee (validity, aliasing, thread context); presence is checked, truth is the author's job.",
        _ => return None,
    })
}

pub fn compile_path(path: &Path) -> Result<String, String> {
    compile_path_parts(path).map(|(runtime, user)| runtime + &user)
}

pub fn compile_path_with_imports(path: &Path, imports: &PackageImports) -> Result<String, String> {
    compile_path_parts_with_imports(path, imports).map(|(runtime, user)| runtime + &user)
}

/// The build driver's incremental view: `(runtime_prefix, program_suffix)`.
/// Concatenating the two reproduces `compile_path` exactly, so `emit-c` stays
/// the authority for what a program means.
pub fn compile_path_parts(path: &Path) -> Result<(String, String), String> {
    let mut program = load_program(path)?;
    let generated = emit_program(&mut program)?;
    let GeneratedC { full, runtime_len } = generated;
    let user = full[runtime_len..].to_owned();
    let mut runtime = full;
    runtime.truncate(runtime_len);
    Ok((runtime, user))
}

pub fn compile_path_parts_with_imports(path: &Path, imports: &PackageImports) -> Result<(String, String), String> {
    let mut program = load_program_with_imports(path, imports)?;
    let generated = emit_program(&mut program)?;
    let GeneratedC { full, runtime_len } = generated;
    let user = full[runtime_len..].to_owned();
    let mut runtime = full;
    runtime.truncate(runtime_len);
    Ok((runtime, user))
}

/// A compilation result together with the exact source units behind it.
/// The driver caches `runtime + user` and later re-checks every unit's digest;
/// nothing here decides whether the output is current.
pub struct TrackedC { pub runtime: String, pub user: String, pub units: Vec<SourceUnit> }

/// The lowered statement tree, printed as text: `ae emit-tree`.
pub fn tree_path(path: &Path) -> Result<String, String> {
    tree::tree_path(path)
}

pub fn tree_path_with_imports(path: &Path, imports: &PackageImports) -> Result<String, String> {
    tree::tree_path_with_imports(path, imports)
}

/// The control-flow graph of each function: blocks whose contents are the
/// statement tree's own statements, printed as text (`ae emit-cfg`).
pub fn cfg_path(path: &Path) -> Result<String, String> {
    cfg::cfg_path(path)
}

pub fn cfg_path_with_imports(path: &Path, imports: &PackageImports) -> Result<String, String> {
    cfg::cfg_path_with_imports(path, imports)
}

/// The MIR: places, rvalues, and explicit temporaries over the CFG, printed
/// as text (`ae emit-mir`).
pub fn mir_path(path: &Path) -> Result<String, String> {
    mir::mir_path(path)
}

pub fn mir_path_with_imports(path: &Path, imports: &PackageImports) -> Result<String, String> {
    mir::mir_path_with_imports(path, imports)
}

/// Which C backend the driver will pick (M2.3). Part of the frontend cache's
/// query key: the two backends produce different C for the same sources.
pub fn codegen_mode() -> &'static str {
    if codegen_mir::enabled() { "mir" } else { "tree" }
}

/// Execute a program directly inside the compiler's MIR/CFG interpreter
/// (`ae test --interp` / `ae run --interp`).
pub fn interpret_path(path: &Path) -> Result<(String, u8), (String, String)> {
    interp::interpret_path(path)
}

pub fn interpret_path_with_imports(path: &Path, imports: &PackageImports) -> Result<(String, u8), (String, String)> {
    interp::interpret_path_with_imports(path, imports)
}

/// `interpret_path_with_imports` with the program's own command line, so
/// `args()` answers what the compiled program answers.
pub fn interpret_path_with_args(path: &Path, imports: &PackageImports, args: &[String]) -> Result<(String, u8), (String, String)> {
    interp::interpret_path_with_args(path, imports, args)
}

/// Compile a file and report what the output depends on, in one pass. This is
/// the only entry point that exposes the unit list; the plain `compile_path`
/// forms stay the authority for what a program means.
pub fn compile_path_tracked(path: &Path) -> Result<TrackedC, String> {
    compile_path_tracked_with_imports(path, &PackageImports::new())
}

pub fn compile_path_tracked_with_imports(path: &Path, imports: &PackageImports) -> Result<TrackedC, String> {
    let t0 = std::time::Instant::now();
    let (mut program, units) = loader::load_with_units_and_imports(path, imports).map_err(String::from)?;
    let t1 = std::time::Instant::now();
    let GeneratedC { full, runtime_len } = emit_program(&mut program)?;
    let t2 = std::time::Instant::now();
    if std::env::var_os("AE_PHASE_SPLIT").is_some() {
        eprintln!("ae phase: load_ms={:.3} emit_ms={:.3}", (t1-t0).as_secs_f64()*1000.0, (t2-t1).as_secs_f64()*1000.0);
    }
    let user = full[runtime_len..].to_owned();
    let mut runtime = full;
    runtime.truncate(runtime_len);
    Ok(TrackedC { runtime, user, units })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod explain_tests;
