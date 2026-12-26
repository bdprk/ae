//! M2.11: In-process execution interpreter with UB / checked-arithmetic /
//! use-after-move / bounds detection (`ae test --interp`, `ae run --interp`).
//!
//! Executes the lowered program directly in the compiler process without
//! invoking a C compiler or linker. Enforces the same runtime invariants as
//! the generated C runtime (`integer overflow`, `division by zero`,
//! `assertion failed`, `array index out of bounds`, `array index out of bounds`,
//! `use of moved ...`), reporting failures in the exact `ae:line:col: msg`
//! diagnostic format.

use std::collections::HashMap;

use super::*;

mod builtins;
mod eval_expr;
mod eval_stmt;
mod json;
mod path;
mod place;

use builtins::*;
use eval_expr::*;
use eval_stmt::*;
use json::*;
use path::*;
use place::*;

const LF_CHAR: char = '\n';

#[derive(Debug, Clone)]
enum Val {
    Int(i64),
    I8(i8),
    I16(i16),
    I32(i32),
    Isize(isize),
    U8(u8),
    U16(u16),
    U32(u32),
    U64(u64),
    Usize(usize),
    F32(f32),
    Float(f64),
    Bool(bool),
    Char(char),
    Unit,
    Str(String),
    Array(Vec<Val>),
    // ADR-0236: a slice parameter's value. Read-only borrows are snapshots in
    // the interpreter (the same model `&vec` uses), so the visible elements
    // are copied and reads never reach across a frame. A mutable slice names
    // the owner slot in the calling frame instead, so stores write back.
    Slice(Vec<Val>),
    SliceMutRef { owner: usize, start: i64, len: i64 },
    VecI(Vec<i64>),
    VecS(Vec<String>),
    VecF(Vec<f64>),
    VecG(Vec<Val>),
    Map(HashMap<String, i64>),
    MapF(HashMap<String, f64>),
    // A string-valued map: the runtime's `ae_maps` family copies values in
    // and out, so the interpreter holds its own `String` copies (no aliasing).
    MapS(HashMap<String, String>),
    // An i64-keyed map: every key in one map is an integer, so the decimal
    // spelling is an injective stand-in. The distinct variants keep `keys()`
    // returning i64 values instead of strings.
    IMap(HashMap<String, i64>),
    IMapS(HashMap<String, String>),
    // An i64-keyed f64 map: the same decimal-key stand-in, float values.
    IMapF(HashMap<String, f64>),
    MapG(HashMap<String, Val>),
    Tokens { base: Rc<str>, sep: Rc<str> },
    Struct(#[allow(dead_code)] usize, HashMap<String, Val>),
    Enum(#[allow(dead_code)] usize, usize, Vec<Val>),
    Closure(usize),
    FnPtr(usize),
    // A raw pointer (M2.12 slice 2): the slot it points at. Pointers are
    // locals-only — no pointer type annotation exists on parameters or
    // returns, so a pointer cannot cross a frame.
    Ptr(usize),
    // The `ptr::null[T]()` constant (spec/unsafe.md 2.1): it names no frame
    // slot, and `is_null` is the only operation that reads it.
    NullPtr,
    Ref(usize),
    // A thread handle (ADR-0214): the sequence number of its stashed result.
    // The interpreter is single-threaded — the spawned callable runs to
    // completion at the spawn site and wait hands back the value, the same
    // observable behavior the compiled backends give a deterministic program.
    Thread(usize),
    // A copy-semantics atomic handle (spec/concurrency.md §8): the index of
    // the shared cell. Cloning the value shares the cell, matching the C
    // struct copy the compiled backends perform.
    Atomic(usize),
    // Shared boxes (ADR-0216, spec/concurrency.md §9), indexed by handle.
    Shared(usize),
    // Mutex and lock guard (ADR-0216, single-threaded interpreter).
    Mutex,
    Guard,
    // Channel handle (M4.3, single-threaded interpreter).
    Chan(usize),
    // Task executor handle (M4.2, ADR-0218).
    Exec(usize),
    // Structured task scope and work-stealing pool (ADR-0220); cancel
    // tokens are ae source since ADR-0224 R2.4.
    TaskScope(usize),
    Pool(usize),
    Moved,
}

enum TaskFrame {
    Block(Vec<Statement>, usize),
    While(Expr, Vec<Statement>),
}

struct TaskState {
    locals: HashMap<usize, Val>,
    stack: Vec<TaskFrame>,
}

enum Flow {
    Next,
    Return(Val),
    Break,
    Continue(usize),
    Exit(u8),
    Trap(String),
}

struct Env<'a> {
    program: &'a Program,
    fns: HashMap<usize, &'a Function>,
    out: String,
    // The program's own command line (`args()`), the way the compiled binary
    // receives it: index 0 names the program, the rest are its arguments.
    args: Vec<String>,
    steps: usize,
    // Spawned results, indexed by handle (ADR-0214). `None` marks a handle
    // whose value wait already took.
    // A spawned body's outcome, replayed at wait: a recorded trap surfaces at
    // the same program point as the compiled backend (ADR-0217).
    threads: Vec<Option<Result<Val, Flow>>>,
    // Atomic cells (spec/concurrency.md §8), indexed by handle: the
    // single-threaded interpreter orders operations naturally, so the cell
    // is a plain i64 and the handle shares it by copy.
    atomics: Vec<i64>,
    // Shared boxes (ADR-0216, spec/concurrency.md §9), indexed by handle.
    shared: Vec<Val>,
    // Channels (M4.3, spec/concurrency.md §10): (buffer, capacity, closed).
    chans: Vec<(std::collections::VecDeque<i64>, i64, bool)>,
    // Task executors (M4.2, ADR-0218): FIFO queues of cooperative tasks.
    execs: Vec<std::collections::VecDeque<TaskState>>,
}

const MAX_STEPS: usize = 5_000_000;

pub fn interpret_path(path: &Path) -> Result<(String, u8), (String, String)> {
    interpret_path_with_imports(path, &PackageImports::new())
}

/// Interpret `path` with the program command line `args` (index 0 names the
/// program). Without one, `args()` reports just the path, the way a compiled
/// binary reports its own executable and nothing else.
pub fn interpret_path_with_imports(path: &Path, imports: &PackageImports) -> Result<(String, u8), (String, String)> {
    interpret_path_with_args(path, imports, &[path.display().to_string()])
}

pub fn interpret_path_with_args(path: &Path, imports: &PackageImports, args: &[String]) -> Result<(String, u8), (String, String)> {
    let program = loader::load_program_with_imports(path, imports).map_err(|e| (String::new(), e))?;
    let mut fns = HashMap::new();
    let mut main_fn = None;
    for file in &program.files {
        for function in file {
            fns.insert(function.id, function);
            if function.is_main {
                main_fn = Some(function);
            }
        }
    }
    let main_fn = main_fn.ok_or_else(|| (String::new(), "program must define a main function".to_owned()))?;
    let mut env = Env { program: &program, fns, out: String::new(), args: args.to_vec(), steps: 0, threads: Vec::new(), atomics: Vec::new(), shared: Vec::new(), chans: Vec::new(), execs: Vec::new() };
    let mut locals: HashMap<usize, Val> = HashMap::new();
    match eval_stmts(&mut env, &main_fn.body, &mut locals, &mut None) {
        Flow::Next | Flow::Return(_) => Ok((env.out, 0)),
        Flow::Exit(code) => Ok((env.out, code)),
        Flow::Trap(msg) => Err((env.out, msg)),
        Flow::Break | Flow::Continue(_) => Err((env.out, "internal: unwound loop control in main".to_owned())),
    }
}

// The map a place names, resolved through the locals (and the caller's, for
// a closure reading a captured map). Kind and storage must agree.
enum MapVal<'a> {
    MapI(&'a mut HashMap<String, i64>),
    MapF(&'a mut HashMap<String, f64>),
    MapS(&'a mut HashMap<String, String>),
    IMapI(&'a mut HashMap<String, i64>),
    IMapS(&'a mut HashMap<String, String>),
    IMapF(&'a mut HashMap<String, f64>),
    MapG(&'a mut HashMap<String, Val>),
    Missing,
}
