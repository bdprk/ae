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

# Emit WAT with WASI `_start` and `"memory"` exports
ae emit-wat --wasi <file.ae>

# Compile directly to a WebAssembly 1.0 binary module
ae build <file.ae> --target=wasm32 -o <out.wasm>

# Compile to a WASI-compatible WebAssembly 1.0 module exporting `_start`
ae build <file.ae> --target=wasm32-wasi -o <out.wasm>
```

When running from a source checkout via Cargo:

```sh
cargo run -- emit-wat <file.ae>
cargo run -- emit-wat --wasi <file.ae>
cargo run -- build <file.ae> --target=wasm32 -o <out.wasm>
cargo run -- build <file.ae> --target=wasm32-wasi -o <out.wasm>
```

## Supported Features

The WebAssembly 1.0 backend lowers the Pure-MIR subset:

- **Scalar types**: `()` (unit), `bool`, `char`, signed and unsigned integers
  (`i8`, `u8`, `i16`, `u16`, `i32`, `u32`, `isize`, `usize`, `i64`, `u64`), and
  floating-point (`f32`, `f64`). Narrow integers normalize to canonical 32-bit
  WebAssembly values.
- **Checked arithmetic & traps**: signed/unsigned overflow and division/remainder
  by zero emit explicit WebAssembly `unreachable` traps rather than wrapping
  silently.
- **Control flow**: structured lowering of MIR basic-block graphs (`if`/`else`,
  `while`/`for` loops, `break`/`continue`, `return`, and `br_table` switches).
- **Linear memory & aggregate types**: structs, fixed-size arrays (`[T; N]`),
  and unit/payload enums are laid out using `TargetSpec::Wasm32Unknown` in a
  linear memory stack frame managed via a mutable `$sp` global (`i32.const`
  initialized at or above `65536` and safely above any active static data).
  Array indexing emits explicit bounds-check traps (`unreachable`).
- **Direct calls & exports**: direct function calls between lowered bodies in
  the module, with each lowered function exported under its symbol/exposure name.
- **Deterministic output**: both `emit_module_wasm` (binary `.wasm`) and
  `emit_module_wat` (WAT text) produce byte-for-byte deterministic output across
  runs.

## ABI, WASI & Static Data Options

`WasmEmitOptions` configures module-level ABI and WASI emission via
`emit_module_wasm_with_options`, `emit_module_wat_with_options`,
`emit_wasm_with_options`, `emit_wat_with_options`, and
`lower_module_with_options`:

- **`export_memory` (default: `true`)**: when linear memory is present, exports
  memory `0` as `"memory"` (kind `0x02`, index `0`) in the binary Export section
  and `(memory (export "memory") <pages>)` in WAT. Set to `false` to keep
  linear memory private.
- **`wasi_start` (default: `false`)**: when enabled and a zero-parameter `main`
  function exists, emits and exports a WASI-compatible `_start () -> ()` wrapper
  that calls `main` and drops any scalar return value.
- **Active static Data section (`0x0B`)**: `StaticDataPool` and
  `attach_static_data` place deduplicated, aligned byte/string slices at low
  linear memory addresses (starting at `DEFAULT_DATA_BASE = 1024`), emit active
  Data segments (`0x0B` in binary, `(data (i32.const <offset>) "...")` in WAT),
  and initialize `$sp` and `memory.initial_pages` safely above all static data.

Unsupported types or MIR constructs return a structured `WasmEmitError`
(`InvalidMir`, `UnsupportedType`, `UnsupportedFeature`, `UnresolvedCall`, or
`EmptyModule`) rather than panicking.

## 1.x Roadmap

The following capabilities are planned for upcoming 1.x releases:

- **WASI host imports**: importing and wiring WASI preview primitives (I/O,
  clock, exit, arguments) for standalone WASI runtimes.
- **Dynamic heap strings & vectors**: WebAssembly linear-memory allocation and
  lowering for `string`, `Vec[T]`, and `Bytes`.
