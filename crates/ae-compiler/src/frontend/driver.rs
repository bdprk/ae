use super::*;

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
        "E0105" => "A value is moved or modified while a borrow (a view binding) of it is still read later. End the borrow before the move or write, or restructure the code so the borrowed data is not touched while the view is live.",
        "E0601" => "A concurrency builtin received a value that is not the handle its signature names (atomic, shared, mutex, chan, exec, pool, thread), or shared_set ran without a live mutex guard. Create the handle with the matching constructor, pass the handle itself, and lock the mutex before a guarded write.",
        "E0301" => "A method or associated function did not resolve on its type: it is not declared, it is written in the wrong call form (receiver method vs associated function), it collides with a field, or the impl names a trait or method that does not exist. Check the impl block, the receiver spelling, and the method name.",
        "E0302" => "A Copy or Drop declaration violates the value model: a Copy type must have only Copy fields (no string, vector, map or owned struct), a Drop implementation requires a non-Copy struct, drop has exactly the 'fn drop(&mut self)' signature, and only compiler-generated drop glue may call it. A type either copies or owns, not both.",
        "E0303" => "A struct field, enum payload, or array element reaches the declaration itself without indirection, so the type would need an infinite layout. Insert an indirection: a raw pointer, a Box[T], a vector, or an enum wrapper whose payload is one of those.",
        "E0401" => "A match pattern violates the enum-match contract: a variant is not named through its enum, a payload pattern is not a plain name, a variant is not covered (the match is not exhaustive), or an arm is unreachable because a wildcard or an earlier arm already covers it. Name each variant as 'Enum::Variant', bind payloads by name, and cover every variant or add one final '_' arm.",
        "E0501" => "A closure or function value does not match the required callable type: a capturing closure was used where a plain fn pointer is required, the Fn/FnMut/FnOnce bound does not match, a closure mutates a captured variable or escapes its frame, or an unsafe/capturing value crossed a spawn/task boundary. Pass a non-capturing function value, change the bound, or keep the closure inside its frame.",
        "E0208" => "A cast or integer literal does not fit the target scalar: char values do not convert to integers implicitly, and a constant literal must be in the target type's MIN..=MAX range. Use an explicit numeric value that fits, or compute the value in i64/f64 and convert deliberately.",
        "E0209" => "A binding's declared type does not match its initializer, or the binding form cannot hold the value: a let local cannot hold a borrow (borrows live in parameters and match bindings) and a view binding is immutable. Change the annotation to the initializer's type, convert explicitly, or bind the value as a parameter/match binding.",
        "E0702" => "A raw-pointer or FFI declaration violates the C boundary: only scalars, '#[repr(C)]' structs, and '*const T'/'*mut T' may cross the C ABI; a mutable pointer needs a 'var' binding; a pointer to an owned value has no tracked owner; and pointer values have no methods. Fix the declaration or type, and keep pointer operations inside the supported unsafe surface.",
        "E0106" => "A borrow or field-move uses an unsupported form: a field cannot be moved out of a Drop-carrying struct or through a borrow, a mutable borrow cannot overlap another borrow in the same statement, a string view cannot be assigned to an owned string variable, a borrowed struct cannot be stored in a local, and a borrowed receiver must be a bare variable. Move the whole owner, end the borrow first, or copy explicitly.",
        "E0107" => "A 'self' or 'Self' name appears outside the context that defines it: 'Self' names the impl target inside an 'impl' block, and 'self' is the first receiver parameter of an inherent impl method. Move the code into the impl block or use the concrete type name.",
        "E0210" => "A '?' expression or Result-like binding does not match the supported propagation shapes: '?' needs an enum shaped { Ok(T), Err(E) } or { Some(T), None }, the enclosing function must return the same enum type, and a unit-carrying variant is used with a bare '?'. Use Result[T, E] or Option[T], and bind a payload only when the variant carries one.",
        "E0211" => "An integer method call does not match its width or arity: checked/wrapping arithmetic methods are defined per integer width, take exactly one argument of the receiver's width, and checked_neg is signed-only. Pass a value of the receiver's type or widen with an explicit cast first.",
        "E0212" => "A call argument or struct field has the wrong type: the message names the expected type. Convert or pass the value with the exact declared type; there are no implicit numeric or text conversions in AE.",
        "E0402" => "An enum variant payload uses a form the layout does not support yet: raw-pointer payloads are rejected because the union slot and the pattern-binding path do not agree on the pointer type. Use Box[T] or another owned payload type for recursive data.",
        "E0502" => "A generic call or bounded generic body does not satisfy the constraint: a generic function needs its type arguments where inference cannot determine them, and a method call on a type parameter must be declared by one of its trait bounds with a matching signature. Add the trait bound or write the type arguments.",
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
