use std::ffi::OsString;

use super::Failure;

/// Single-page machine-readable AE language specification (`ae spec`).
const AE_SPEC: &str = r#"# AE Language Specification (Single-Page Reference)

## 1. Execution & Compilation Model
- Single authoritative pipeline: `ae-syntax -> ae-hir -> ae-typeck -> ae-mir -> (ae-codegen-c | ae-codegen-wasm | ae-mir::eval)`.
- Zero GC, deterministic RAII destruction (`Drop`), local non-lexical borrow checking (`ae-mir::borrowck`) without explicit lifetime annotations.
- Editions: `edition = "2026"` (1.0.x compatibility) and `edition = "2027"` (2.0 target). Edition differences are normalized at the `ae-syntax`/`ae-hir` boundary.

## 2. Modules & Imports
- Edition 2027 structured paths:
  - `use std::fs;` -> call `fs::read_text(path)?`
  - `use std::io::{Reader, Writer};`
  - `use ./workspace as ws;`
- Prefix rules: `std::` (standard library), `<pkg>::` (`ae.toml` dependency), `./` or `super::` (current package).

## 3. Keywords & Prelude
- Keywords (~32): `fn`, `let`, `var`, `const`, `struct`, `enum`, `trait`, `impl`, `type`, `use`, `pub`, `if`, `else`, `match`, `while`, `for`, `in`, `loop`, `break`, `continue`, `return`, `defer`, `unsafe`, `extern`, `as`, `dyn`, `where`, `self`, `Self`, `true`, `false`.
- Prelude types: `Option` (`Some`/`None`), `Result` (`Ok`/`Err`), `String`, `str`, `Bytes`, `Vec`, `Map`, `Set`, `Box`.
- Prelude traits: `Copy`, `Clone`, `Drop`, `Eq`, `Ord`, `Hash`, `Display`, `Iterator`, `From`, `Into`.
- Prelude macros/builtins: `print`, `println`, `eprintln`, `assert`, `panic`.

## 4. Orthogonal Type System
- Scalars: `i8..i64`, `u8..u64`, `isize`, `usize`, `f32`, `f64`, `bool`, `char`, `()`, `!`.
- Composites: tuples `(T1, T2)`, fixed arrays `[T; N]`, slices `&[T]`/`&mut [T]`, borrows `&T`/`&mut T`, raw pointers `*const T`/`*mut T`, nominal ADTs `Adt[Args...]`, function pointers `fn(Args) -> Ret`, closures, `dyn Trait`.
- Generic containers: `Vec[T]`, `Map[K, V]` (`K: Eq + Hash`), `Set[T]` (`T: Eq + Hash`).

## 5. Ownership, Borrowing & Cleanup
- Values move by default unless the type implements `Copy`. Use `.clone()` for explicit deep copies.
- Second-class references (`&T`, `&mut T`, `str`, `&[T]`) are valid as parameters, locals, and function-scoped return views; long-lived cross-references use `Arena[T]` + indices.
- `defer { ... }` executes in LIFO order on scope exit and `?` early return.

## 6. Control Flow & Error Handling
- Blocks, `if`/`else`, and `match` are expressions.
- Unified error propagation with `?` on `Result[T, E]` and `Option[T]`.
- Guard destructuring: `let Some(x) = expr else { return ...; };`.

## 7. Standard Library Layers (`std/core -> std/alloc -> std/os`)
- `std::core`: `ops`, `cmp`, `clone`, `iter`, `option`, `result`, `fmt`, `str`, `utf8`, `slice`, `math`, `time`, `mem`, `ptr`, `hash`.
- `std::alloc`: `allocator`, `vec`, `map`, `set`, `deque`, `string`, `bytes`, `boxed`.
- `std::os`: `fs`, `path`, `io`, `env`, `proc`, `time`, `sync`, `task`, `net`, `json`, `toml`, `log`, `test`, `sys`.

## 8. CLI Quick Reference
- `ae check [--json] [path]` — type/borrow check (JSON includes diagnostics).
- `ae run [--interp|--release] [path]` — execute via C11 or `ae-mir::eval`.
- `ae test [path] [filter]` — run test suite.
- `ae build [path] -o <out> [--target=wasm32|wasm32-wasi]` — build native or WASM.
- `ae fmt [--check] <path>` — canonical formatter.
- `ae spec` — print this single-page specification.
"#;

pub(super) fn cmd_spec(args: &[OsString]) -> Result<u8, Failure> {
    if args.len() > 1 {
        return Err(Failure::usage("usage: ae spec"));
    }
    print!("{AE_SPEC}");
    Ok(0)
}
