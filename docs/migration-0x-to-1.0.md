# Migrating from AE 0.1 / 0.2 to 1.0 (`edition = "2026"`)

This guide walks through upgrading an existing `edition = "0.1"` or `"0.2"` AE package to `edition = "2026"` on AE 1.0.2. For the full compatibility contract, see [compatibility.md](compatibility.md) and [spec/stability.md](../spec/stability.md).

## 1. Quick migration workflow

Run the automated migration tool on your package, then verify with `ae check` and `ae test`:

```sh
ae fix --migrate path/to/package
ae check path/to/package
ae test path/to/package
```

`ae fix --migrate <package>` is **idempotent**: running it a second time reports `no changes`. It rewrites `.ae` sources under `src/` and updates `edition = "2026"` in `ae.toml`. To migrate a single standalone file instead of a package, pass `ae fix --migrate path/to/file.ae`.

## 2. Container spellings

In `edition = "0.1"` and `"0.2"`, lowercase `vec[T]`, `map[K, V]`, and `vec[...]` literals are still accepted with a per-file deprecation warning. In `edition = "2026"`, the canonical capitalized spellings are required:

| 0.1 / 0.2 | 1.0 (`edition = "2026"`) | Notes |
|---|---|---|
| `vec[T]` | `Vec[T]` | Type position (locals, parameters, fields, returns) |
| `map[K, V]` | `Map[K, V]` | Type position |
| `vec[1, 2, 3]` | `Vec[1, 2, 3]` | Container literal |
| `vec[]` | `Vec[]` | Empty vector literal (element type inferred from context or annotation) |

`ae fix --migrate` performs this rewrite token-wise: `vec` becomes `Vec`, and `map[...]` becomes `Map[...]` only when the brackets contain a top-level comma, leaving variables named `map` or index expressions like `map[0]` untouched.

## 3. `Bytes` vs `String` split

AE 1.0 separates raw byte buffers from text at the type boundary:

- `String` (the text spelling of `string`) remains the text type; character operations check UTF-8 boundaries.
- `Bytes` in [std/alloc/bytes.ae](../std/alloc/bytes.ae) is a nominal struct (`pub struct Bytes { data: Vec[u8] }`), distinct from both `String` and a bare `Vec[u8]`.
- Convert explicitly at boundaries using `bytes_from_text`, `bytes_from_i64_vec`, `bytes_is_utf8`, `bytes_to_string`, and `bytes_as_text`, and inspect bytes with `bytes_length`, `bytes_is_empty`, `bytes_byte_at`, and `bytes_slice`.

In [std/std/fs.ae](../std/std/fs.ae), choose the function matching your data:

- **Binary data:** `read_bytes(path, offset, max_bytes) -> BytesResult` or `read_bytes_value(path, offset, max_bytes) -> ByteReadResult` (and `read(path) -> ByteReadResult`).
- **UTF-8 text:** `read_to_string(path) -> ReadResult` (validates UTF-8) or `read_text(path) -> ReadResult`.

## 4. Moved builtins (`cancel_*` and `timer_*`)

The former `cancel_*` and `timer_*` compiler builtins now live in standard-library modules:

- **Cancellation tokens** ([std/std/sync/cancel.ae](../std/std/sync/cancel.ae)): `cancel_new`, `cancel_trigger`, `cancel_complete`, `cancel_is_set` (backed by `atomic` cells).
- **Timers** ([std/std/task/timer.ae](../std/std/task/timer.ae)): `Timer`, `timer_new`, `timer_ready`, `timer_cancel`.

When migrating a file with `ae fix --migrate <file.ae>`, missing `use` imports for moved builtins are inserted automatically. In a package migration, add the corresponding `use` imports if your code calls `cancel_*` or `timer_*` without them.

## 5. Cross-edition interoperability

You do not need to migrate all dependencies at once. Every package declares its own `edition` in `ae.toml`, and each source file is parsed under the edition of the package that contains it:

- A binary or library on `edition = "2026"` can depend on and link cleanly against an `edition = "0.2"` (or `"0.1"`) dependency.
- The 0.2 dependency continues to parse with its own edition grammar (emitting deprecation warnings if it still uses `vec[T]`/`map[K, V]`), while your 2026 package enforces canonical 1.0 syntax.

## 6. Post-migration checklist

1. Confirm `edition = "2026"` is set under `[package]` in `ae.toml`.
2. Re-run `ae fix --migrate <package>` and verify it reports `no changes`.
3. Run `ae check <package>` and `ae test <package>` (plus `ae vet <package>` if you enforce `ae fmt --check`).
4. Review [stabilization/breaking-changes.md](stabilization/breaking-changes.md) if you are migrating custom `Iterator` implementations or lockfiles (`ae update` refreshes `ae.lock` to v1).
