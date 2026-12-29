# AE Language Specification

Each AE block is a complete program. The following output block gives its
standard output. Use an Edition 2026 package unless the heading says otherwise.

## Files and commands

Write UTF-8 source in `.ae` files. A program starts at `fn main()`. Line
comments begin with `//`. Names are case-sensitive. Statements end with `;`
except for control structures and blocks. Declare functions at file scope.
Use `pub` for declarations that other modules may import.

- `ae new demo` creates a package with `ae.toml` and `src/main.ae`.
- `ae check --json demo` emits diagnostics for tools. Use `ae check --render demo`
  for source excerpts and `ae explain E0102` for a diagnostic explanation.
- `ae run main.ae` compiles and runs a file. Append `--interp` to interpret
  MIR or `--release` for an optimized build. Pass program arguments after `--`.
- `ae audit [project] [--offline] [--dev]` compares direct and transitive
  dependency declarations with the root package's `[authority]` table.
  Each capability set to `true` by a dependency requires an explicit `true`
  grant at the root. Missing or denied grants produce exit status 1.
  Use `--dev` to include root development dependencies. The report shows
  each dependency's `unsafe.forbid` setting. It does not infer permissions
  from source code or enforce a runtime sandbox.
- `ae build demo -o app` builds a native executable. For the WebAssembly
  subset add `--target=wasm32` or `--target=wasm32-wasi`.
- `ae fmt --check demo` checks formatting. `ae test demo` runs package tests.
  `ae spec` prints this reference without reading a project.

## Values and control flow

`let` binds an immutable value. `var` allows assignment. Types follow a colon.
Signed and unsigned integers have widths 8, 16, 32 and 64, plus `isize` and
`usize`. Plain integer literals default to `i64`. Other scalar types include
`f32`, `f64`, `char`, `bool` and unit `()`. Use `as` for numeric casts.
Integer overflow and division by zero trap. `&&` and `||` short-circuit.
Conditions require booleans. Use `if` and `else` for branches, `while` or
`loop` for repetition, and `break` or `continue` to leave or advance a loop.
The upper bound of `..` is exclusive. `print` appends a newline.

```ae
fn main() {
    let scores = [4, 7, 9];
    var total: i64 = 0;
    for i in 0..len(scores) {
        if scores[i] < 5 { continue; }
        total += scores[i];
    }
    assert(total == 16);
    print(total);
}
```
```text
16
```

## Ownership and collections

An array literal has fixed length. `Vec[T]` grows with `push` and shrinks
with `pop`. Indexes start at zero and are bounds checked. A `string` owns
UTF-8 bytes. Its length counts bytes. Use `&string` for a read-only view.
Passing an owned value by value, assigning it or returning it transfers
ownership. A moved binding cannot be read until reinitialized. Scalars copy.
Use `&` to share a read and `&mut` for exclusive mutation. A borrow must
stay within its owner's lifetime. Raw pointer operations require `unsafe`.

```ae
struct Counter { value: i64 }
fn bump(n: &mut Counter) { n.value += 1; }

fn main() {
    var count = Counter { value: 1 };
    bump(&mut count);
    var values: Vec[i64] = Vec[3];
    push(values, count.value);
    print(values[1]);
}
```
```text
2
```

## Functions, data and errors

Type parameters use square brackets. A function gives its result type after
`->`. Omit the result for unit. Struct fields are accessed with `.`. An
`impl` groups methods, and a `trait` declares a shared interface. An enum
has named alternatives that may carry data. Match all cases or use a final
`_` arm. `Option[T]` represents presence with `Some` or absence with `None`.
`Result[T, E]` represents success with `Ok` or failure with `Err`.

Use `?` on a binding initializer to unpack success or return the error.
`defer` registers a block when execution reaches it. On scope exit the most
recent registration runs first, including on early return or propagation.
The result of a return is evaluated before cleanup. Owned locals are
released automatically on scope exit. A trap is not a recoverable error.

```ae
fn identity[T](x: T) -> T { return x; }

fn read(ok: bool) -> Result[i64, string] {
    if ok { return Result::Ok(41); }
    return Result::Err("missing");
}

fn next(ok: bool) -> Result[i64, string] {
    defer { print("done"); }
    let n = read(ok)?;
    return Result::Ok(identity[i64](n + 1));
}

fn main() {
    match next(true) {
        Result::Ok(n) => { print(n); }
        Result::Err(message) => { print(message); }
    }
}
```
```text
done
42
```

## Modules and Edition 2027

Set `edition` in the manifest's `[package]` section. Edition 2026 uses quoted
paths such as `use "std/core/ascii.ae";`. Relative imports resolve from the
importing file. Edition 2027 uses structured standard library paths and
capitalized `Vec`. Run `ae fix --edition 2027 demo` to migrate a package,
then check it and run its tests. Import `std::os::fs` for file helpers or
`std::core::ascii` for byte classification. Call imported public functions
by their declared names.

```ae
use std::core::ascii;

fn main() {
    print(ascii_is_digit(55));
}
```
```text
true
```
