# WebAssembly Target (`wasm32`)

AE includes a standalone, zero-dependency Pure-MIR to WebAssembly 1.0 backend in
[`crates/ae-codegen-wasm`](../crates/ae-codegen-wasm/src/lib.rs). The crate is
compiled with `#![forbid(unsafe_code)]`, targets
`TargetSpec::Wasm32Unknown`, and emits both binary `.wasm` modules and
deterministic WebAssembly Text (`.wat`) directly from validated Pure-MIR
(`ae_mir::Body`) without invoking an external C compiler or assembler.

## CLI Usage

No C toolchain (`AE_CC` / `gcc`) is required to emit WAT or build a `.wasm`
module:

```sh
# Emit deterministic WebAssembly Text (WAT) to stdout
ae emit-wat <file.ae>

# Compile directly to a WebAssembly 1.0 binary module
ae build <file.ae> --target=wasm32 -o <out.wasm>
```

When running from a source checkout via Cargo:

```sh
cargo run -- emit-wat <file.ae>
cargo run -- build <file.ae> --target=wasm32 -o <out.wasm>
```

## Supported Features (MVP)

The WebAssembly 1.0 backend currently lowers the scalar Pure-MIR subset:

- **Scalar types**: `()` (unit), `bool`, `char`, signed and unsigned integers
  (`i8`, `u8`, `i16`, `u16`, `i32`, `u32`, `isize`, `usize`, `i64`, `u64`), and
  floating-point (`f32`, `f64`). Narrow integers normalize to canonical 32-bit
  WebAssembly values.
- **Checked arithmetic & traps**: signed/unsigned overflow and division/remainder
  by zero emit explicit WebAssembly `unreachable` traps rather than wrapping
  silently.
- **Control flow**: structured lowering of MIR basic-block graphs (`if`/`else`,
  `while`/`for` loops, `break`/`continue`, `return`, and `br_table` switches).
- **Direct calls & exports**: direct function calls between lowered bodies in
  the module, with each lowered function exported under its symbol/exposure name.
- **Deterministic output**: both `emit_module_wasm` (binary `.wasm`) and
  `emit_module_wat` (WAT text) produce byte-for-byte deterministic output across
  runs.

Unsupported types or MIR constructs return a structured `WasmEmitError`
(`InvalidMir`, `UnsupportedType`, `UnsupportedFeature`, `UnresolvedCall`, or
`EmptyModule`) rather than panicking.

## 1.x Roadmap

The following capabilities are planned for upcoming 1.x releases:

- **WASI host imports**: importing and wiring WASI preview primitives (I/O,
  clock, exit, arguments) for standalone WASI runtimes.
- **Linear-memory strings & vectors**: WebAssembly linear-memory allocation and
  lowering for `string`, `Vec[T]`, `Bytes`, and aggregate types.
