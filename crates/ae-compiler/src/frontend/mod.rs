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
mod tests {
    use super::*;
    use super::prelude::{result_generic_enum, specialize_result_variants};

    // ADR-0235 slice 1: the generic vector constructor names its interned
    // element type and maps onto the C family that currently carries it.
    #[test]
    fn generic_vector_constructor_names_and_c_families() {
        let mut ctx = CompileContext::new();
        let int = ctx.intern_vector_elem(Type::Int(IntTy::I64));
        let number = Type::Vector(int);
        assert_eq!(number.name(&ctx), "Vec[i64]");
        assert_eq!(c_output::c_type_field(number, &ctx), "ae_gvec");
        assert!(number.owned(), "a vector owns its storage");
        let text = ctx.intern_vector_elem(Type::String);
        assert_eq!(Type::Vector(text).name(&ctx), "Vec[string]");
        assert_eq!(c_output::c_type_field(Type::Vector(text), &ctx), "ae_strvec");
        let float = ctx.intern_vector_elem(Type::Float(FloatTy::F64));
        assert_eq!(c_output::c_type_field(Type::Vector(float), &ctx), "ae_gvec");
        let view = Type::VectorRef(text);
        assert_eq!(view.name(&ctx), "&Vec[string]");
        assert_eq!(c_output::c_type_field(view, &ctx), "const ae_strvec *");
        assert!(!view.owned(), "a borrow owns nothing");
        let bool_id = ctx.intern_vector_elem(Type::Bool);
        let bool_vec = Type::Vector(bool_id);
        assert_eq!(bool_vec.name(&ctx), "Vec[bool]");
        assert_eq!(c_output::vector_family(&ctx, bool_id), "ae_gvec");
        assert_eq!(bool_vec.c_temp(&ctx), "ae_gvec ");
    }

    // ADR-0235 slice 2: generic map and array constructors name their
    // interned types and map onto the C families that currently carry them.
    #[test]
    fn generic_map_and_array_constructors_names_and_c_families() {
        let mut ctx = CompileContext::new();
        let m_int_id = ctx.intern_map_types(Type::String, Type::Int(IntTy::I64));
        let m_int = Type::MapOf(m_int_id);
        assert_eq!(m_int.name(&ctx), "Map[string, i64]");
        assert_eq!(c_output::map_family(&ctx, m_int_id), "ae_map");
        assert!(m_int.owned(), "a map owns its storage");
        let m_f64_id = ctx.intern_map_types(Type::String, Type::Float(FloatTy::F64));
        let m_f64 = Type::MapOf(m_f64_id);
        assert_eq!(m_f64.name(&ctx), "Map[string, f64]");
        assert_eq!(c_output::map_family(&ctx, m_f64_id), "ae_mapf");
        assert_eq!(ctx.find_map_types(Type::String, Type::Float(FloatTy::F64)), Some(m_f64_id));

        let arr_elem = ctx.intern_array_elem(Type::Int(IntTy::I64));
        let arr = Type::ArrayOf(arr_elem, 4);
        assert_eq!(arr.name(&ctx), "&[i64; 4]");
        assert!(!arr.owned(), "a borrowed array owns nothing");
        assert_eq!(ctx.find_array_elem(Type::Int(IntTy::I64)), Some(arr_elem));
    }

    // P2.4: every preset result family derives from the one generic Result
    // declaration, and the two multi-value families name the prelude payload
    // structs (ADR-0234). This pins the family order the C ids depend on.
    #[test]
    fn prelude_result_families_are_result_instantiations() {
        let (enums, names) = prelude_enums();
        let result = result_generic_enum();
        for (index, (alias, args)) in prelude_result_families().iter().enumerate() {
            assert_eq!(enums[index].name, *alias);
            assert_eq!(names[*alias], index);
            let variants = specialize_result_variants(&result, args);
            assert_eq!(enums[index].variants, variants);
            assert_eq!(variants[0].1, vec![args[0]]);
            assert_eq!(variants[1].1, vec![Type::String]);
            assert!(enums[index].aliases.contains(&"Result"));
        }
        assert_eq!(names["WriteResult"], names["IntResult"]);
        let structs = prelude_payload_structs();
        assert_eq!(structs[0].name, "FileInfo");
        assert_eq!(structs[1].name, "CommandOutput");
        assert!(matches!(prelude_result_families()[3].1[0], Type::Struct(0)));
        assert!(matches!(prelude_result_families()[6].1[0], Type::Struct(1)));
    }

    // The audit's P0.2 acceptance: two programs compiled one after the
    // other must not answer from each other's registries. Function ids
    // restart at 0 for every program, so a leaked `unsafe fn` at id 0
    // would make the second program's safe function id 0 unsafe.
    #[test]
    fn compilation_registries_do_not_leak_between_programs() {
        // Program A: an `unsafe fn` at id 0 (E0704 wants the doc comment).
        let a = "/// Preconditions: v is a valid i64; single-threaded context.\nunsafe fn risky(v: i64) -> i64 { return v * 2; }\nfn main() { unsafe { print(risky(1)); } }";
        let (_, ctx_a) = compile_with_context(a).expect("program A compiles");
        assert!(ctx_a.is_unsafe_fn(0), "program A registers its unsafe fn at id 0");
        // Program B: id 0 is an ordinary safe function. Each compilation owns
        // its own CompileContext, so Program B starts from empty registries.
        let b = "fn safe(v: i64) -> i64 { return v + 1; }\nfn main() { print(safe(1)); }";
        let (_, ctx_b) = compile_with_context(b).expect("program B compiles");
        assert!(!ctx_b.is_unsafe_fn(0), "the unsafe marker leaked from program A");

        // Pointees: a program with an address cast fills the registry; the
        // next one starts from empty.
        let c = "fn main() { var v = 1; let raw = &mut v as *mut i64; print(2); }";
        let (_, ctx_c) = compile_with_context(c).expect("program C compiles");
        assert!(ctx_c.types.pointee_count() > 0, "the cast registered a pointee");
        let (_, ctx_plain) = compile_with_context("fn main() { print(3); }").expect("plain program compiles");
        assert_eq!(ctx_plain.types.pointee_count(), 0, "the pointee registry carried entries across programs");

        // Extern names: same rule for the C-symbol map.
        let d = "/// Preconditions: size is a positive byte count; the block is released once.\nextern \"C\" fn ae_std_alloc(size: i64, line: i64, column: i64) -> *mut i64;\nfn main() { unsafe { let _slot = ae_std_alloc(8, 1, 1); } print(1); }";
        let (_, ctx_d) = compile_with_context(d).expect("program D compiles");
        assert!(ctx_d.extern_name(0).is_some(), "the extern declaration registered");
        let (_, ctx_plain2) = compile_with_context("fn main() { print(4); }").expect("plain program 2 compiles");
        assert_eq!(ctx_plain2.extern_name(0), None, "an extern entry leaked from the previous program");
    }

    #[test] fn rejects_invalid_semantics() {
        for s in ["fn main() { let x = 1; x = 2; }", "fn main() { print(x); }", "fn main() { let x = x; }", "fn main() { var x = 1; let x = 2; }", "fn main() { print(9223372036854775808); }", "fn main() { print(1) }", "fn main() {} junk"] { assert!(compile(s).is_err(), "{s}"); }
    }
    #[test] fn rejects_type_errors() {
        for s in [
            "fn main() { if 1 { print(1); } }",
            "fn main() { while 1 { break; } }",
            "fn main() { print(true + 1); }",
            "fn main() { if true < false { print(1); } }",
            "fn main() { if 1 < true { print(1); } }",
            "fn main() { let x = 1; x = true; }",
            "fn main() { let b = true; b = 1; }",
            "fn main() { print(!1); }",
            "fn main() { print(-true); }",
            "fn main() { assert(1); }",
            "fn main() { let a = [\"hi\"]; }",
            "fn main() { let a = [1, true]; }",
            "fn main() { let x = 1 && true; }",
            "fn main() { if 1 == 1 && 2 { print(1); } }",
        ] { assert!(compile(s).is_err(), "{s}"); }
    }
    #[test] fn accepts_typed_programs() {
        for s in [
            "fn main() { let flag = true; if flag && !false { print(true); } }",
            "fn main() { print(true == true); print(false != true); }",
            "fn is_even(n: i64) -> bool { return n % 2 == 0; } fn main() { print(is_even(4) || is_even(3)); }",
            "fn pick(flag: bool, a: i64, b: i64) -> i64 { if flag { return a; } else { return b; } } fn main() { print(pick(1 < 2, 3, 4)); }",
            "fn main() { print(\"hello, 世界\"); print(true); print(1 < 2 && 2 < 3); assert(1 == 1); }",
        ] { assert!(compile(s).is_ok(), "{s}"); }
    }
    #[test] fn i8_u8_frontend_accepts_and_rejects_width_rules() {
        let parse_ok = |source: &str| -> Result<(), String> {
            let mut shared: SharedFunctions = HashMap::new();
            let mut structs: Vec<StructDef> = Vec::new();
            let mut struct_names: HashMap<String, usize> = HashMap::new();
            let (mut enums, mut enum_names) = prelude_enums();
            let mut generics = prelude_generics();
            let mut ctx = CompileContext::new();
            let mut next_id = 0usize;
            let functions = parse_source(
                "", source, &mut shared, &mut structs, &mut struct_names,
                &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
            ).map_err(|d| d.to_string())?;
            for function in &functions {
                let mut mir_fn = mir::lower_function(function, &ctx);
                mir::optimize_function(&mut mir_fn);
                mir::elaborate_drops(&mut mir_fn);
                mir::validate(&mir_fn, &ctx)?;
            }
            Ok(())
        };

        let valid = "
            struct Pair { a: i8, b: u8 }
            fn step(x: i8, y: u8) -> i8 {
                let n = -x;
                let s = n + (1 as i8);
                let b = (y & (15 as u8)) << (1 as u8);
                let ok = x < s && y >= b;
                let wide = s as i64;
                let flt = y as f64;
                let back_i = flt as i8;
                let back_u = wide as u8;
                let p = Pair { a: (-128) as i8, b: 255 as u8 };
                if ok { return back_i + (back_u as i8) + p.a; }
                return 127 as i8;
            }
            fn main() {
                let r = step(10 as i8, 20 as u8);
                print(r);
            }
        ";
        assert!(parse_ok(valid).is_ok(), "{:?}", parse_ok(valid));

        for bad in [
            "fn main() { let x = 128 as i8; }",
            "fn main() { let x = (-129) as i8; }",
            "fn main() { let x = 256 as u8; }",
            "fn main() { let x = (-1) as u8; }",
            "fn main() { let a = 1 as i8; let b = 2; let c = a + b; }",
            "fn main() { let a = 1 as i8; let b = 2 as u8; let c = a + b; }",
            "fn main() { let a = 1 as u8; let b = -a; }",
            "fn main() { let a = 1 as i8; let b = 2 as u8; let c = a < b; }",
        ] {
            assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
        }
    }
    #[test] fn all_int_widths_frontend_accepts_and_rejects_width_rules() {
        let parse_ok = |source: &str| -> Result<(), String> {
            let mut shared: SharedFunctions = HashMap::new();
            let mut structs: Vec<StructDef> = Vec::new();
            let mut struct_names: HashMap<String, usize> = HashMap::new();
            let (mut enums, mut enum_names) = prelude_enums();
            let mut generics = prelude_generics();
            let mut ctx = CompileContext::new();
            let mut next_id = 0usize;
            let functions = parse_source(
                "", source, &mut shared, &mut structs, &mut struct_names,
                &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
            ).map_err(|d| d.to_string())?;
            for function in &functions {
                let mut mir_fn = mir::lower_function(function, &ctx);
                mir::optimize_function(&mut mir_fn);
                mir::elaborate_drops(&mut mir_fn);
                mir::validate(&mir_fn, &ctx)?;
            }
            Ok(())
        };

        let valid = "
            struct AllInts {
                a: i16, b: i32, c: isize,
                d: u16, e: u32, f: u64, g: usize,
            }
            fn take_all(p: AllInts) -> usize {
                let x = -p.a + (1 as i16);
                let y = p.b << (1 as i32);
                let z = -p.c - (1 as isize);
                let u = p.d + (1 as u16);
                let v = p.e & (7 as u32);
                let w = p.f ^ (3 as u64);
                let s = p.g + (x as usize) + (y as usize) + (z as usize) + (u as usize) + (v as usize) + (w as usize);
                let f = s as f64;
                return f as usize;
            }
            fn main() {
                let p = AllInts {
                    a: (-32768) as i16, b: 2147483647 as i32, c: (-1) as isize,
                    d: 65535 as u16, e: 4294967295 as u32, f: 9223372036854775807 as u64, g: 0 as usize,
                };
                print(take_all(p));
            }
        ";
        assert!(parse_ok(valid).is_ok(), "{:?}", parse_ok(valid));

        for bad in [
            "fn main() { let x = 32768 as i16; }",
            "fn main() { let x = (-32769) as i16; }",
            "fn main() { let x = (-1) as u16; }",
            "fn main() { let x = 65536 as u16; }",
            "fn main() { let x = 2147483648 as i32; }",
            "fn main() { let x = (-2147483649) as i32; }",
            "fn main() { let x = (-1) as u32; }",
            "fn main() { let x = 4294967296 as u32; }",
            "fn main() { let x = (-1) as u64; }",
            "fn main() { let x = (-1) as usize; }",
            "fn main() { let a = 1 as isize; let b = 2; let c = a + b; }",
            "fn main() { let a = 1 as usize; let b = 2 as u64; let c = a + b; }",
            "fn main() { let a = 1 as u16; let b = -a; }",
            "fn main() { let a = 1 as u32; let b = -a; }",
            "fn main() { let a = 1 as u64; let b = -a; }",
            "fn main() { let a = 1 as usize; let b = -a; }",
        ] {
            assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
        }
    }
    #[test] fn wave3a_f32_char_unit_ptr_usize_frontend() {
        let parse_ok = |source: &str| -> Result<(), String> {
            let mut shared: SharedFunctions = HashMap::new();
            let mut structs: Vec<StructDef> = Vec::new();
            let mut struct_names: HashMap<String, usize> = HashMap::new();
            let (mut enums, mut enum_names) = prelude_enums();
            let mut generics = prelude_generics();
            let mut ctx = CompileContext::new();
            let mut next_id = 0usize;
            let functions = parse_source(
                "", source, &mut shared, &mut structs, &mut struct_names,
                &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
            ).map_err(|d| d.to_string())?;
            for function in &functions {
                let mut mir_fn = mir::lower_function(function, &ctx);
                mir::optimize_function(&mut mir_fn);
                mir::elaborate_drops(&mut mir_fn);
                mir::validate(&mir_fn, &ctx)?;
            }
            Ok(())
        };

        let valid = "
            fn side_effect(u: ()) {
                let c = 'a';
                let d = '\\u{4E2D}';
                if c < d { return; }
                return ();
            }
            fn take_f32(x: f32) -> f32 {
                let y = -x + (1.5 as f32);
                let z = (y as f64) as f32;
                let n = 10 as f32;
                return z * n;
            }
            fn main() {
                let u = ();
                side_effect(u);
                let f = take_f32(2.5 as f32);
                print(f);
                let c = (65 as u32) as char;
                let code = c as u32;
                print(c);
                print(code);
                var v = 42;
                unsafe {
                    let p = &mut v as *mut i64;
                    let addr = p as usize;
                    let q = addr as *mut i64;
                    *q = 99;
                }
                return;
            }
        ";
        assert!(parse_ok(valid).is_ok(), "{:?}", parse_ok(valid));

        for bad in [
            "fn main() { let a = 1.0 as f32; let b = a + 1.0; }",
            "fn main() { let a = 1.0 as f32; let b = a % (2.0 as f32); }",
            "fn main() { let c = 'a' + 'b'; }",
            "fn main() { let c = -'a'; }",
            "fn main() { let c = 'a' as i64; }",
            "fn main() { let c = 65 as char; }",
            "fn main() { let x = 1; let p = &x as *const i64; let a = p as usize; }",
            "fn main() { let a = 0 as usize; let p = a as *const i64; }",
        ] {
            assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
        }
    }
    #[test] fn wave3b_int_methods_frontend() {
        let parse_ok = |source: &str| -> Result<(), String> {
            let mut shared: SharedFunctions = HashMap::new();
            let mut structs: Vec<StructDef> = Vec::new();
            let mut struct_names: HashMap<String, usize> = HashMap::new();
            let (mut enums, mut enum_names) = prelude_enums();
            let mut generics = prelude_generics();
            let mut ctx = CompileContext::new();
            let mut next_id = 0usize;
            let functions = parse_source(
                "", source, &mut shared, &mut structs, &mut struct_names,
                &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
            ).map_err(|d| d.to_string())?;
            for function in &functions {
                let mut mir_fn = mir::lower_function(function, &ctx);
                mir::optimize_function(&mut mir_fn);
                mir::elaborate_drops(&mut mir_fn);
                mir::validate(&mir_fn, &ctx)?;
            }
            Ok(())
        };

        let valid = "
            fn add_checked(a: i8, b: i8) -> Option[i8] {
                let v = a.checked_add(b)?;
                return Option[i8]::Some(v);
            }
            fn main() {
                let a = 127 as i8;
                let w1 = a.wrapping_add(1 as i8);
                let w2 = ((-128) as i8).wrapping_neg();
                let s1 = a.saturating_add(10 as i8);
                let u = (5 as u8).saturating_sub(20 as u8);
                let wu = (1 as u64).wrapping_neg();
                let res = add_checked(a, 1 as i8);
                match res {
                    Option::Some(v) => { print(v); }
                    Option::None => { print(w1); print(w2); print(s1); print(u); print(wu); }
                }
            }
        ";
        assert!(parse_ok(valid).is_ok(), "{:?}", parse_ok(valid));

        for bad in [
            "fn main() { let x = (1 as i8).checked_add(1 as i64); }",
            "fn main() { let x = (1 as i8).wrapping_add(1 as u8); }",
            "fn main() { let x = (1 as i8).wrapping_add(); }",
            "fn main() { let x = (1 as u8).checked_neg(); }",
            "fn main() { let x = (1.0).wrapping_add(1.0); }",
            "fn main() { let x = true.wrapping_add(false); }",
        ] {
            assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
        }
    }
    #[test] fn p2_2_copy_semantics_frontend() {
        let parse_ok = |source: &str| -> Result<(), String> {
            let mut shared: SharedFunctions = HashMap::new();
            let mut structs: Vec<StructDef> = Vec::new();
            let mut struct_names: HashMap<String, usize> = HashMap::new();
            let (mut enums, mut enum_names) = prelude_enums();
            let mut generics = prelude_generics();
            let mut ctx = CompileContext::new();
            let mut next_id = 0usize;
            let functions = parse_source(
                "", source, &mut shared, &mut structs, &mut struct_names,
                &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
            ).map_err(|d| d.to_string())?;
            for function in &functions {
                let mut mir_fn = mir::lower_function(function, &ctx);
                mir::optimize_function(&mut mir_fn);
                mir::elaborate_drops(&mut mir_fn);
                mir::validate(&mir_fn, &ctx)?;
            }
            Ok(())
        };

        let valid = "
            #[derive(Copy)]
            struct Point { x: i64, y: i64 }

            #[repr(C)]
            #[derive(Copy)]
            struct Handle { fd: i32 }

            #[derive(Copy)]
            enum Tag { A(i64), B }

            #[derive(Copy)]
            struct Pair[A, B] { first: A, second: B }

            fn take_point(p: Point) -> i64 { return p.x + p.y; }
            fn dup[T: Copy](x: T) -> T { return x; }

            fn main() {
                let p = Point { x: 1, y: 2 };
                let p2 = p;
                let s1 = take_point(p);
                let s2 = take_point(p2);
                let p3 = dup[Point](p);
                let h = Handle { fd: 3 as i32 };
                let h2 = h;
                let t = Tag::A(10);
                let t2 = t;
                let pair = Pair[i8, u8] { first: 1 as i8, second: 2 as u8 };
                let pair2 = pair;
                let n = dup[i8](1 as i8);
                print(s1 + s2 + p2.x + (h2.fd as i64) + (n as i64));
                match t2 { Tag::A(v) => { print(v); } Tag::B => { print(0); } }
                print(pair2.first);
            }
        ";
        assert!(parse_ok(valid).is_ok(), "{:?}", parse_ok(valid));

        for bad in [
            "#[derive(Copy)]\nstruct Bad { s: string }\nfn main() {}",
            "#[derive(Copy)]\nenum Bad { S(string) }\nfn main() {}",
            "#[derive(Copy)]\nstruct DropCopy { x: i64 }\nimpl DropCopy { fn drop(&mut self) -> i64 { return 0; } }\nfn main() {}",
            "#[derive(Copy)]\nfn bad() {}\nfn main() {}",
            "#[derive(Copy)]\nstruct Pair[T] { v: T }\nfn main() { let p = Pair[string] { v: \"a\" }; }",
        ] {
            assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
        }
    }
    #[test] fn rejects_invalid_string_literals() {
        for s in ["fn main() { print(\"bad \\q\"); }", "fn main() { print(\"open }", "fn main() { print(\"\n\"); }"] { assert!(compile(s).is_err(), "{s}"); }
    }
    #[test] fn diagnostics_include_unicode_aware_position() {
        let e = compile("// 中文\nfn main() { print(@); }").unwrap_err();
        assert!(e.starts_with("2:19:"), "{e}");
    }
    #[test] fn malformed_inputs_do_not_panic() {
        // Deterministic corpus of arbitrary UTF-8 tokens and punctuation.
        let alphabet = ["a", "0", " ", "\n", "{", "}", "[", "]", "(", ")", ";", "+", "=", "/", "\"", "\\", "中", "🙂", "\0"];
        let mut state = 0x953c_16a7_4d82_13efu64;
        for _ in 0..5000 {
            let mut text = String::new();
            state ^= state << 13; state ^= state >> 7; state ^= state << 17;
            let len = (state as usize) % 150;
            for _ in 0..len {
                state ^= state << 13; state ^= state >> 7; state ^= state << 17;
                text.push_str(alphabet[(state as usize) % alphabet.len()]);
            }
            let result = std::panic::catch_unwind(|| compile(&text));
            assert!(result.is_ok(), "compiler panicked on {text:?}");
        }
    }
    #[test] fn token_positions_handle_unicode_and_newlines() {
        let tokens = lex("// 😀\nfn main() {\n print(1 + 2);\n}").unwrap();
        let plus = tokens.iter().find(|t| t.kind == Kind::Plus).unwrap();
        assert_eq!((plus.line, plus.column), (3, 10));
        let eof = tokens.last().unwrap();
        assert_eq!((eof.line, eof.column), (4, 2));
    }
    #[test] fn arithmetic_and_variables_compile() {
        assert!(compile("fn main() { let x = 2; var y = x + 3 * 4; y = y / 2; print(y); }").is_ok());
    }
    #[test]
    fn runtime_units_attach_leading_comments_to_the_function() {
        // A `//` comment (and the blank lines above it) belongs to the function
        // below, so pruning that function also drops its explanation instead of
        // leaving it in every generated program.
        let units = runtime_units("// explanation\n\nstatic void ae_x(void) { }\n");
        let function = units.iter().find(|(name, _)| name.is_some()).expect("function unit");
        assert!(function.1.starts_with("// explanation"), "{}", function.1);
        // A comment above code that is not a function stays in the always-kept
        // text, otherwise the file header would vanish with the first pruned
        // function.
        let units = runtime_units("// header\n#include <stdio.h>\n");
        assert!(units.iter().all(|(name, _)| name.is_none()));
        assert!(units[0].1.contains("// header"));
        // A multi-line block comment is not moved into a function unit.
        let units = runtime_units("/* banner\n   here */\nstatic void ae_y(void) { }\n");
        let function = units.iter().find(|(name, _)| name.is_some()).expect("function unit");
        assert!(!function.1.contains("banner"), "{}", function.1);
    }

    #[test] fn runtime_units_name_marker_regions_across_their_functions() {
        // `// unit: <name>` turns the following non-function text into a prune
        // unit with that name; the name spans the region's functions, because
        // globals are often interrupted by the functions serving them, and
        // `// unit: -` ends the region.
        let units = runtime_units(concat!(
            "static int ae_one(void) { return 1; }\n",
            "// unit: ae_state\n",
            "// Region doc.\n",
            "static int ae_state_g = 0;\n",
            "static int ae_get(void) { return ae_state_g; }\n",
            "// unit: -\n",
            "static int ae_loose = 5;\n",
            "static int ae_last(void) { return ae_loose; }\n",
        ));
        let named: Vec<&str> = units.iter().filter_map(|(name, _)| name.as_deref()).collect();
        assert_eq!(named, ["ae_one", "ae_state", "ae_get", "ae_last"], "{named:?}");
        let region = units.iter().find(|(name, _)| name.as_deref() == Some("ae_state")).unwrap();
        assert!(region.1.contains("// Region doc.") && region.1.contains("ae_state_g = 0"), "{}", region.1);
        let loose = units.iter().find(|(name, body)| name.is_none() && body.contains("ae_loose")).unwrap();
        assert!(loose.1.contains("ae_loose = 5"), "{}", loose.1);
        // The marker lines themselves never reach the output.
        assert!(!units.iter().any(|(_, body)| body.contains("// unit:")), "{named:?}");
    }

    #[test] fn prune_runtime_drops_unneeded_windows_header() {
        let prefix = concat!(
            "#ifdef _WIN32\n",
            "#ifndef WIN32_LEAN_AND_MEAN\n",
            "#define WIN32_LEAN_AND_MEAN\n",
            "#endif\n",
            "#include <windows.h>\n",
            "#endif\n",
            "static void ae_plain(void) { }\n",
            "static void ae_win(void) { /* win32-header */ }\n",
        );
        let (plain, len) = prune_runtime(prefix, "", &[], &[], "", "int main(void) { ae_plain(); return 0; }\n");
        assert!(plain[..len].contains(WIN32_HEADER_OMITTED), "header should be dropped");
        assert!(!plain[..len].contains(WIN32_HEADER_INCLUDE), "include line must be gone");
        assert!(!plain.contains("ae_win"), "unreachable Win32 function must be pruned");

        let (win, len) = prune_runtime(prefix, "", &[], &[], "", "int main(void) { ae_win(); return 0; }\n");
        assert!(win[..len].contains(WIN32_HEADER_INCLUDE), "header must stay for Win32 functions");
        assert!(win[..len].contains(WIN32_HEADER_MARKER));
    }
    #[test] fn every_win32_dependent_runtime_function_is_marked() {
        // Audit only: this token list does not drive the build. A future Win32
        // helper added without the marker either keeps the header (harmless) or
        // fails to compile with a missing declaration, which the generated-C
        // suite catches. A missing marker can never change runtime behaviour.
        const WIN32_DECLS: &[&str] = &[
            "wchar_t", "MultiByteToWideChar", "WideCharToMultiByte", "CP_UTF8",
            "FILETIME", "GetSystemTimeAsFileTime", "GetEnvironmentVariableW",
            "GetCurrentDirectoryW", "GetFileAttributesW", "WIN32_FIND_DATAW",
            "WIN32_FILE_ATTRIBUTE_DATA", "FindFirstFileW", "CreateProcessW",
            "STARTUPINFOW", "GetLastError", "RemoveDirectoryW", "DeleteFileW",
            "CreateDirectoryW", "MoveFileExW", "SetCurrentDirectoryW",
            "GetStdHandle", "GetConsoleMode", "WriteConsoleW",
            "GetCommandLineW", "CommandLineToArgvW", "LocalFree", "lstrlenW",
            "CreateThread", "WaitForSingleObject", "CloseHandle", "ExitThread",
            "CreateMutexA", "ReleaseMutex",
            "InitializeSRWLock", "AcquireSRWLockExclusive", "ReleaseSRWLockExclusive",
            "InitializeConditionVariable", "SleepConditionVariableSRW",
            "WakeConditionVariable", "WakeAllConditionVariable", "Sleep",
            "ConvertThreadToFiber", "CreateFiber", "SwitchToFiber", "DeleteFiber", "ConvertFiberToThread",
        ];
        let sources = [("runtime.c", include_str!("../runtime.c")), ("runtime_ex.c", include_str!("../runtime_ex.c"))];
        assert!(sources[0].1.contains(WIN32_HEADER_INCLUDE), "include line must still exist in runtime.c");
        let mut checked = 0usize;
        let mut declared_users = 0usize;
        for (file, source) in sources {
            for (name, text) in runtime_units(source) {
                let Some(name) = name else { continue; };
                if !WIN32_DECLS.iter().any(|needle| text.contains(needle)) { continue; }
                checked += 1;
                // Either the header is kept for this function, or the runtime
                // declares the entry point itself -- and then the declaration has
                // to be there, or the program builds without a prototype.
                assert!(text.contains(WIN32_HEADER_MARKER) || text.contains(WIN32_DECLARED_MARKER),
                    "{file}: {name} uses a Win32 declaration but carries neither marker");
                if text.contains(WIN32_DECLARED_MARKER) && !text.contains(WIN32_HEADER_MARKER) {
                    declared_users += 1;
                }
            }
        }
        assert!(checked >= 16, "expected at least 16 Win32-dependent functions, found {checked}");
        assert!(declared_users >= 3, "expected the declared-marker functions to exist, found {declared_users}");
        // The other direction: every symbol the runtime declares for itself is
        // audited above, so a hand-written declaration cannot slip in unmarked.
        // The declarations live inside the functions that call them (top-level
        // text is always kept, so a program that never prints would carry them),
        // which is why this scan trims the indentation.
        let mut declared = 0usize;
        for line in sources[0].1.lines().map(|line| line.trim_start()) {
            if !line.starts_with("extern ") { continue; }
            // A `__declspec(dllimport)` attribute carries parentheses of its
            // own; strip it before looking for the parameter list (whose
            // parentheses may also be preceded by a function-pointer
            // parameter's `(*name)` shape, so the first one after the
            // attribute is the declaration's own list only for the plain
            // prototypes this runtime writes).
            let mut head = line;
            if let Some(at) = head.find("__declspec(") {
                let close = head[at..].find(')').expect("attribute has a closing parenthesis");
                head = &head[at + close + 1..];
            }
            let open = head.find('(').expect("declaration has a parameter list");
            let name = head[..open].rsplit(' ').next().unwrap().trim_start_matches('*');
            assert!(WIN32_DECLS.contains(&name), "self-declared Win32 symbol not in the audit list: {name}");
            declared += 1;
        }
        assert_eq!(declared, 29, "expected twenty-nine self-declared Win32 entry points");
    }

    #[test]
    fn capability_tables_match_the_real_operator_rules() {
        // ADR-40: a constraint whitelist must be a subset of the types that
        // actually support the operation, or the declaration would promise
        // something the per-instantiation type checker cannot deliver.
        let ctx = CompileContext::new();
        for &ty in AUDIT_TYPES {
            if Bound::Add.allows(ty, &[], &[]) { assert!(Capability::Add.supports(ty), "Add admits {}", ty.name(&ctx)); }
            if Bound::Ord.allows(ty, &[], &[]) { assert!(Capability::Ord.supports(ty), "Ord admits {}", ty.name(&ctx)); }
            if Bound::Eq.allows(ty, &[], &[]) { assert!(Capability::Eq.supports(ty), "Eq admits {}", ty.name(&ctx)); }
        }
    }

    #[test]
    fn capability_audit_agrees_with_per_instantiation_checks() {
        // Differential test: with no constraint the audit steps aside and the
        // per-instantiation check decides. bool + bool must still fail while
        // i64, f64 and string pass.
        let body = "fn f[T](a: T, b: T) -> T { return a + b; }";
        for (ty, args, expected) in [
            ("i64", "1, 2", true), ("f64", "1.0, 2.0", true),
            ("string", "\"x\", \"y\"", true), ("bool", "true, false", false),
        ] {
            let source = format!("{body} fn main() {{ print(f[{ty}]({args})); }}");
            assert_eq!(compile(&source).is_ok(), expected, "{ty}: {source}");
        }
        // Copy still admits bool, so the declaration is rejected even when the
        // function is never instantiated: the error moves to the declaration.
        let weak = "fn f[T: Copy](a: T, b: T) -> T { return a + b; } fn main() { print(1); }";
        let err = compile(weak).unwrap_err();
        assert!(err.contains("declares T: Copy") && err.contains("bool"), "{err}");
        assert!(err.contains("1:5:"), "diagnostic must point at the constraint: {err}");
        // Narrowing the effective set to the supported types fixes it.
        assert!(compile("fn f[T: Add](a: T, b: T) -> T { return a + b; } fn main() { print(f[i64](1, 2)); }").is_ok());
        assert!(compile("fn f[T: Ord](a: T, b: T) -> T { return a + b; } fn main() { print(f[f64](1.0, 2.0)); }").is_ok());
    }

    #[test]
    fn capability_audit_rejects_weak_constraints_without_false_positives() {
        for source in [
            "fn f[T: Add](a: T, b: T) -> T { return a - b; } fn main() { print(1); }",
            "fn f[T: Add](a: T, b: T) -> T { return a % b; } fn main() { print(1); }",
            "fn f[T: Eq](a: T, b: T) -> bool { return a && b; } fn main() { print(1); }",
            "fn f[T: Copy](a: T, b: T) -> bool { return a < b; } fn main() { print(1); }",
            "fn f[T: Copy](a: T, b: T) -> T { let y = a; return y + b; } fn main() { print(1); }",
        ] {
            assert!(compile(source).is_err(), "weak constraint accepted: {source}");
        }
        for source in [
            "fn f[T: Add](a: T, b: T) -> T { return a + b; } fn main() { print(f[i64](1, 2)); }",
            "fn f[T: Ord](a: T, b: T) -> T { let t = a + b; if t > a { return t; } return b; } fn main() { print(f[i64](1, 2)); }",
            "fn f[T: Eq](a: T, b: T) -> bool { return a == b; } fn main() { print(f[bool](true, false)); }",
            "fn f[T: Copy](a: T) -> T { return a; } fn main() { print(f[i64](1)); }",
            // An operator on a concrete-typed variable is never attributed to T.
            "fn f[T: Eq](a: T, n: i64) -> i64 { return n + 1; } fn main() { print(f[i64](1, 2)); }",
            // An unconstrained generic keeps ADR-33 behaviour.
            "fn f[T](a: T, b: T) -> T { return a + b; } fn main() { print(f[i64](1, 2)); }",
        ] {
            if let Err(err) = compile(source) { panic!("valid declaration rejected: {source}: {err}"); }
        }
    }

    #[test]
    fn generic_declarations_share_one_token_buffer_per_file() {
        // ADR-41: before this change every declaration cloned the whole token
        // stream and source text, which is O(N^2) in the number of declarations.
        let mut shared = HashMap::new();
        let mut structs = Vec::new();
        let mut struct_names = HashMap::new();
        let (mut enums, mut enum_names) = prelude_enums();
        let mut generics = prelude_generics();
        let mut ctx = CompileContext::new();
        let mut next_id = 0usize;
        let source = "fn f[T: Add](a: T, b: T) -> T { return a + b; }\n\
fn g[U: Ord](a: U, b: U) -> U { return a + b; }\n\
fn h[V: Eq](a: V, b: V) -> bool { return a == b; }\n\
fn main() { print(f[i64](1, 2)); print(g[i64](3, 4)); print(h[bool](true, true)); }";
        parse_source("", source, &mut shared, &mut structs, &mut struct_names,
            &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id).unwrap();
        assert_eq!(generics.fn_defs.len(), 3, "expected three generic declarations");
        let tokens = Rc::clone(&generics.fn_defs[0].tokens);
        let text = Rc::clone(&generics.fn_defs[0].source);
        for def in &generics.fn_defs[1..] {
            assert!(Rc::ptr_eq(&tokens, &def.tokens), "each declaration copied the token stream");
            assert!(Rc::ptr_eq(&text, &def.source), "each declaration copied the source text");
        }
        assert_eq!(&*text, source);
    }
}

#[cfg(test)]
mod explain_tests {
    use super::explain;
    use std::collections::BTreeSet;

    /// Every code the compiler or lexer assigns must have text to explain it.
    /// The scan reads string literals shaped like a diagnostic code; a code that
    /// exists only in a comment is ignored, a code assigned without an entry fails.
    #[test]
    fn every_assigned_code_has_an_explanation() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut pending = vec![root.join("src"), root.join("crates")];
        let mut codes = BTreeSet::new();
        while let Some(directory) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&directory) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() { pending.push(path); continue; }
                if path.extension().and_then(|ext| ext.to_str()) != Some("rs") { continue; }
                let Ok(text) = std::fs::read_to_string(&path) else { continue };
                let mut at = 0;
                while let Some(found) = text[at..].find("\"E") {
                    let start = at + found + 1;
                    let rest = &text[start..];
                    let bytes = rest.as_bytes();
                    if bytes.len() > 5
                        && bytes[1..5].iter().all(u8::is_ascii_digit)
                        && !bytes[5].is_ascii_digit()
                    {
                        codes.insert(rest[..5].to_owned());
                    }
                    at = start;
                }
            }
        }
        assert!(codes.len() >= 10, "scan found too few codes: {codes:?}");
        for code in codes {
            assert!(explain(&code).is_some(), "no explanation registered for {code}");
        }
    }

    #[test]
    fn p2_2_drop_trait_and_order_frontend() {
        use super::*;
        let parse_with_structs = |source: &str| -> Result<(Vec<Function>, Vec<StructDef>), String> {
            let mut shared: SharedFunctions = HashMap::new();
            let mut structs: Vec<StructDef> = Vec::new();
            let mut struct_names: HashMap<String, usize> = HashMap::new();
            let (mut enums, mut enum_names) = prelude_enums();
            let mut generics = prelude_generics();
            let mut ctx = CompileContext::new();
            let mut next_id = 0usize;
            let functions = parse_source(
                "", source, &mut shared, &mut structs, &mut struct_names,
                &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
            ).map_err(|d| d.to_string())?;
            Ok((functions, structs))
        };

        // 1. `impl Drop for T` with omitted return (`-> ()`) sets `drop_returns_unit = true`.
        let (_, structs) = parse_with_structs("
            struct Guard { id: i64 }
            impl Drop for Guard {
                fn drop(&mut self) { print(self.id); }
            }
            fn main() {
                let a = Guard { id: 1 };
                let b = Guard { id: 2 };
            }
        ").expect("impl Drop with omitted return");
        assert!(structs[0].drop_fn.is_some());
        assert!(structs[0].drop_returns_unit);

        // 2. `impl Drop for T` with explicit `-> ()` sets `drop_returns_unit = true`.
        let (_, structs) = parse_with_structs("
            struct Guard { id: i64 }
            impl Drop for Guard {
                fn drop(&mut self) -> () { print(self.id); }
            }
            fn main() { let g = Guard { id: 1 }; }
        ").expect("impl Drop with -> ()");
        assert!(structs[0].drop_fn.is_some());
        assert!(structs[0].drop_returns_unit);

        // 3. Legacy `fn drop(&mut self) -> i64` keeps `drop_returns_unit = false`.
        let (_, structs) = parse_with_structs("
            struct Guard { id: i64 }
            impl Guard {
                fn drop(&mut self) -> i64 { print(self.id); return 0; }
            }
            fn main() { let g = Guard { id: 1 }; }
        ").expect("legacy drop -> i64");
        assert!(structs[0].drop_fn.is_some());
        assert!(!structs[0].drop_returns_unit);

        // 4. Reverse declaration order in `Statement::Frees` (later `b` freed before earlier `a`).
        let (functions, _) = parse_with_structs("
            struct Guard { id: i64 }
            impl Drop for Guard {
                fn drop(&mut self) { print(self.id); }
            }
            fn main() {
                let a = Guard { id: 1 };
                let b = Guard { id: 2 };
            }
        ").expect("reverse drop order");
        let main_fn = functions.iter().find(|f| f.id == 1).expect("main");
        let frees = main_fn.body.iter().find_map(|s| match s {
            Statement::Frees(items) => Some(items),
            _ => None,
        }).expect("main frees");
        assert_eq!(frees.len(), 2);
        assert!(frees[0].0 > frees[1].0, "expected reverse declaration order, got {frees:?}");

        // 5. Rejections.
        for bad in [
            "trait Drop { fn drop(&mut self); } fn main() {}",
            "#[derive(Copy)] struct C { x: i64 } impl Drop for C { fn drop(&mut self) {} } fn main() {}",
            "struct G { x: i64 } impl G { fn drop(&mut self) {} } impl Drop for G { fn drop(&mut self) {} } fn main() {}",
            "struct G { x: i64 } impl Drop for G { pub fn drop(&mut self) {} } fn main() {}",
            "struct G { x: i64 } impl Drop for G { fn drop(&mut self) {} } fn main() { var g = G { x: 1 }; g.drop(); }",
            "struct G { x: i64 } impl Drop for G { fn drop(&mut self) {} } fn main() { var g = G { x: 1 }; G::drop(&mut g); }",
        ] {
            assert!(parse_with_structs(bad).is_err(), "expected error for: {bad}");
        }
    }

    #[test]
    fn p2_3_fn_ptrs_frontend() {
        use super::*;
        let parse_ok = |source: &str| -> Result<Vec<Function>, String> {
            let mut shared: SharedFunctions = HashMap::new();
            let mut structs: Vec<StructDef> = Vec::new();
            let mut struct_names: HashMap<String, usize> = HashMap::new();
            let (mut enums, mut enum_names) = prelude_enums();
            let mut generics = prelude_generics();
            let mut ctx = CompileContext::new();
            let mut next_id = 0usize;
            let functions = parse_source(
                "", source, &mut shared, &mut structs, &mut struct_names,
                &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
            ).map_err(|d| d.to_string())?;
            for function in &functions {
                let mut mir_fn = mir::lower_function(function, &ctx);
                mir::optimize_function(&mut mir_fn);
                mir::elaborate_drops(&mut mir_fn);
                mir::validate(&mir_fn, &ctx)?;
            }
            Ok(functions)
        };

        let valid = "
            fn double(x: i64) -> i64 { return x * 2; }
            fn noop(x: i64) { print(x); }
            #[derive(Copy)]
            struct Holder { cb: fn(i64) -> i64, side: fn(i64) }
            struct Wrapper[T] { val: T }
            enum Action { Run(fn(i64) -> i64), None }
            fn pick(flag: bool) -> fn(i64) -> i64 {
                if flag { return double; }
                return |x: i64| -> i64 { return x + 10; };
            }
            fn higher() -> fn(i64) -> fn(i64) -> i64 {
                return pick_wrap;
            }
            fn pick_wrap(x: i64) -> fn(i64) -> i64 {
                return pick(x > 0);
            }
            fn main() {
                var f = double;
                let a = f(3);
                f = |x: i64| -> i64 { return x + 1; };
                let b = f(3);
                let h = Holder { cb: double, side: noop };
                let h2 = h;
                let c = h.cb(4);
                let d = (h2.cb)(5);
                (h.side)(a + b + c + d);
                let e = pick(false)(7);
                let w = Wrapper[fn(i64) -> i64] { val: double };
                let opt = Option[fn(i64) -> i64]::Some(double);
                let act = Action::Run(|x: i64| -> i64 { return x * 3; });
                print(e + w.val(2));
                match opt {
                    Option::Some(g) => { print(g(1)); }
                    Option::None => { print(0); }
                }
                match act {
                    Action::Run(g) => { print(g(2)); }
                    Action::None => { print(0); }
                }
            }
        ";
        parse_ok(valid).expect("valid fn ptr program");

        for bad in [
            "fn main() { let k = 1; let h = Holder { cb: |x: i64| -> i64 { return x + k; } }; } struct Holder { cb: fn(i64) -> i64 }",
            "unsafe fn risky(x: i64) -> i64 { return x; } fn main() { let f = risky; }",
            "fn takes_bool(b: bool) -> i64 { return 0; } struct Holder { cb: fn(i64) -> i64 } fn main() { let h = Holder { cb: takes_bool }; }",
            "fn bad(cb: fn(&string) -> &string) -> i64 { return 0; } fn main() {}",
        ] {
            assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
        }
    }

    #[test]
    fn p2_3_first_class_closures_frontend() {
        use super::*;
        let parse_ok = |source: &str| -> Result<Vec<Function>, String> {
            let mut shared: SharedFunctions = HashMap::new();
            let mut structs: Vec<StructDef> = Vec::new();
            let mut struct_names: HashMap<String, usize> = HashMap::new();
            let (mut enums, mut enum_names) = prelude_enums();
            let mut generics = prelude_generics();
            let mut ctx = CompileContext::new();
            let mut next_id = 0usize;
            let functions = parse_source(
                "", source, &mut shared, &mut structs, &mut struct_names,
                &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
            ).map_err(|d| d.to_string())?;
            for function in &functions {
                let mut mir_fn = mir::lower_function(function, &ctx);
                mir::optimize_function(&mut mir_fn);
                mir::elaborate_drops(&mut mir_fn);
                mir::validate(&mir_fn, &ctx)?;
            }
            Ok(functions)
        };

        let valid = "
            fn double(x: i64) -> i64 { return x * 2; }
            fn apply[F: Fn(i64) -> i64](f: F, x: i64) -> i64 { return f(x); }
            fn apply_copy[F: Fn(i64) -> i64 + Copy](f: F, x: i64) -> i64 { return f(x) + f(x); }
            fn run_mut[F: FnMut(i64) -> i64](var f: F, x: i64) -> i64 { return f(x); }
            fn run_once[F: FnOnce() -> string](f: F) -> string { return f(); }
            fn make_adder(base: i64) -> impl Fn(i64) -> i64 {
                return |x: i64| -> i64 { return x + base; };
            }
            fn main() {
                let offset = 10;
                let add_off = |x: i64| -> i64 { return x + offset; };
                print(apply(add_off, 5));
                print(apply(|x: i64| -> i64 { return x + offset; }, 7));
                print(apply(double, 3));
                print(apply_copy(add_off, 2));
                var total = 1;
                let inc = |x: i64| -> i64 { total = total + x; return total; };
                print(run_mut(inc, 4));
                let s = \"owned\";
                let take = || -> string { return s; };
                print(run_once(take));
                let s2 = \"borrowed\";
                print(apply(|x: i64| -> i64 { return len(s2) + x; }, 3));
                let adder = make_adder(20);
                print(adder(5));
                print(apply(adder, 6));
            }
        ";
        parse_ok(valid).expect("valid first-class closure program");

        for bad in [
            // Calling FnOnce parameter twice -> E0102
            "fn bad_once[F: FnOnce() -> i64](f: F) -> i64 { return f() + f(); } fn main() { let s = \"hi\"; print(bad_once(|| -> i64 { let t = s; return len(t); })); }",
            // Returning closure that borrows a &string parameter -> escaping borrow
            "fn bad_ret(s: &string) -> impl Fn() -> i64 { return || -> i64 { return len(s); }; } fn main() {}",
            // Mutating an immutable `let` capture -> rejected
            "fn main() { let x = 0; let f = || -> i64 { x = 1; return x; }; }",
        ] {
            assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
        }
    }
}

