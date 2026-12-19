# Standard Library and Built-in Migration Specification (M1.10 / M1.11 / M3.1 target)

Status: **target specification** — not yet implemented. Per the plan's Spec-First rule this document lands before the implementation; each section gains a positive/negative test pair as its slice merges. It transcribes decisions already made in the plan (§2.2 hard rules, §4.1 layering, §5.3 freeze list and migration policy) into enforceable rules, grounded in the exact inventory of today's built-ins.

## 1. Design Rules

### Hard Rules:
1. **Implement Once, Use for Any Type** (plan §2.2.1): containers, result types, and iterators are generic at the standard-library level. Hand-written container families per element type and pre-defined result enums are prohibited from this point on (the freeze is already in force, plan §5.3). [R:stdlib.implement-once]
2. **Minimal Built-ins** (plan §2.2.2): the compiler retains only primitives that cannot be expressed in the language — memory, arithmetic, syscall bridges (I/O, process, clock). Everything else becomes standard-library modules invoked via method syntax. [R:stdlib.minimal-builtins]
3. **No Behavior Change in Migration**: a migrated built-in and its stdlib replacement are observably identical (outputs, exit codes, diagnostics) unless a documented improvement supersedes them, in which case the old name's alias keeps the old behavior for its one-version grace period. [R:stdlib.migration-compat]
4. **The Reserved-Name Set Shrinks Monotonically**: every name removed from `RESERVED` stays removed; a deprecated alias is an ordinary library name, not a compiler built-in.

### Non-Goals (this cycle):
- No package registry (M3.6) — this document covers the in-tree standard library only.
- No concurrency/networking primitives (`thread`, `task`, `net` — M4 scope, listed here only as reserved layer names).

## 2. Layering (plan §4.1)

| Layer | Depends on | Contents |
|---|---|---|
| `core` | nothing (no allocation, no OS) | primitive type methods, `Option[T]`/`Result[T, E]`, iterators, slices, `str`, formatting traits, atomics | [R:stdlib.layering]
| `alloc` | `core` | `Box[T]`, `Vec[T]`, `String`, `Map[K, V]` (SwissTable style), `Set[T]`, `Deque[T]`, `BTreeMap[K, V]`, `Rc[T]`, `Arc[T]`, `Arena` |
| `std` | `core` + `alloc` | `fs`, `path`, `io` (buffered, streams), `env`, `process`, `time`, `thread`*, `task`*, `sync`*, `net`*, `fmt`, `hash`, `rand`, `json`, `csv`, `regex`, `log`, `test` |

\* M4 deliverables; the layer slots are reserved so M3 does not paint itself into a corner.

Official extensions versioned independently (plan §4.1): `http`, `tls`, `sqlite`, `postgres`, `serde`, `cli`, `tensor`, `gpu`, `gui`, `python`.

## 3. The Migration Inventory

The compiler's reserved-name registry (`RESERVED`, `crates/ae-compiler/src/frontend/mod.rs`) is the exact surface to dissolve. Every name below migrates to a method or module function; the compiler keeps only the primitives marked **[keep]**.

| Domain | Today's built-ins | Destination |
|---|---|---|
| Containers | `vec` literals, `vec[string]`/`vec[f64]`, `vec[T]` for Copy/owned/nested elements (ADR-0235), `strvec_new`, `f64vec_new`, `push`, `pop`, `sort`, `reverse` | `alloc::Vec[T]` — `v.push(x)`, `v.pop()`, `v.sort()`, `v.reverse()`; `vec[T]::new()` |
| Maps | `map_new`, `f64map_new`, `map_put`, `map_get`, `map_has`, `map_remove`, `map_inc`, `keys` | `alloc::Map[K, V]` — `m.put(k, v)`, `m.get(k) -> Option[V]`, `m.has(k)`, `m.remove(k)`, `m.entry(k).or_insert(0)`, `m.keys()` |
| Strings | `bytes`, `contains`, `slice`, `split`, `join`, `lines`, `count_lines_with`, `trim`, `starts_with`, `ends_with`, `find`, `utf8_len`, `utf8_prefix`, `to_string`, `parse_int`, `slice_view`, `tokenize` | `core::str` / `alloc::String` — `s.contains(p)`, `s.split(sep)`, `s.find(p) -> Option[usize]`, `s.trim()`, `s.lines()`, `s.bytes()`, `s.parse[T]()`, `s.tokenize(sep)` |
| Numbers | `to_f64`, `to_i64`, `sqrt`, `abs`, `floor`, `ceil`, `round`, `exp`, `log`, `sin`, `cos`, `pow`, `atan2`, `min`, `max` | `core` numeric methods — `n.to_f64()`, `f.sqrt()`, `f.min(o)`; `min`/`max` keep the NaN-ignoring, ±0-total-order semantics (ADR-64) |
| Files & paths | `read_file`, `write_file`, `try_read_file`, `try_write_file`, `try_append_file`, `try_list_dir`, `try_file_info`, `try_copy_file`, `try_rename_path`, `try_remove_file`, `try_create_dir`, `try_remove_dir`, `path_exists`, `path_is_dir`, `path_join`, `path_name`, `path_parent` | `std::fs` / `std::path` — `fs::read_to_string(path)?`, `fs::write(path, text)?`, `path.join(name)` |
| Environment & process | `env`, `args`, `cwd`, `set_cwd`, `read_stdin`, `read_stdin_line`, `run_command`, `sleep_ms`, **[keep]** `exit` | `std::env` / `std::process` — `env::get(name)?`, `env::args()`, `process::run(cmd)` |
| Output | **[keep]** `print` (as `print`/`println`, the console bridge), **[keep]** `write_stdout`/`write_stderr` (raw byte sinks without a newline; the streaming and terminal-control bridge), `assert` (moves to the `test` convention) | `std::fmt` for the interpolation form `"{x:>8.2}"` (M1.12, compile-time parsed) |
| JSON | `json_get`, `json_int`, `json_bool`, `json_len`, `json_has` | `std::json` — `json::get(doc, "$.a.b")` survives until derive-based serialization (M3.3) replaces it |
| FFI layout | **[keep]** `c_size_of`, `c_align_of`, `c_offset_of` | stays with the `#[repr(C)]` family (`spec/unsafe.md` §5) — not a stdlib item; `c_size_of`/`c_align_of` also answer an ordinary struct's natural allocation layout |

The nine preset result enums (`ReadResult` … `FloatResult`) and the shape-compatible custom-enum contract dissolve into `Result[T, E]` + `Option[T]` (M1.11, P2.4): every preset family is the `Result[payload, string]` instantiation of the one generic declaration, the family names remain pattern aliases, and the C runtime's macro ids are generated from the registered enum ids (ADR-0233). Fallible built-ins therefore return `Result`-shaped values, `?` propagates the one generic type, and the one-family-per-function restriction disappears with it.

## 4. Migration Policy (plan §5.3)

1. Each slice lands one domain: spec + positive/negative tests → implementation → examples migrated → snapshots blessed → ADR.
2. Old names remain **deprecated aliases** for one version: they compile, emit a deprecation warning naming the replacement, and are removed at the next version boundary.
3. The alias layer is written in the language itself (wrapper functions/methods), not in the compiler — so removal deletes library code, not compiler surface.
4. `examples/` migrates per slice; the Go-comparison set (M1.13) runs only after the last alias is gone.
5. Performance gate (M1.14): map/text/sum workloads after migration must be within 10% of the pre-freeze baseline (benchmark report per change batch).

## 4a. Implemented 1.0 surfaces (2026-12-01, extended 2026-12-02)

- `std/alloc/bytes.ae` — the nominal `Bytes` struct (`pub struct Bytes { data:
  Vec[u8] }`) and its surface (`bytes_new`, `bytes_from_text`,
  `bytes_from_i64_vec`, `bytes_length`, `bytes_is_empty`, `bytes_byte_at`,
  `bytes_slice`, `bytes_as_text`, `bytes_is_utf8`, `bytes_to_string`).
- `std/std/fs.ae` — `ByteReadResult` (`Ok(Bytes)` / `Err(string)`) and
  `read_bytes_value(path, offset, max_bytes)`, which converts the builtin
  `try_read_file_bytes` `BytesResult::Ok(Vec[i64])` payload into an owned
  `Bytes`; the underlying `read_bytes`/`read_to_string` surfaces are unchanged.
- `std/alloc/allocator.ae` — the `Allocator` contract, `SystemAllocator` and
  the `allocator_alloc`/`allocator_free` call surface over the `ae_std_*`
  runtime bridge.
- `std/std/time.ae` — wall-clock `now_seconds`/`now_millis`, `Instant`
  (`instant_now`, `elapsed_millis`, `elapsed_seconds`) and the
  `Duration` value helpers; `std/core/time.ae` owns the `Duration` type.
- `std/std/io/reader.ae` — the chunked `ByteReader` and concrete `BufReader`
  with `read`/`read_line`/`eof`; `std/std/io/file_reader.ae` adds a file
  cursor.
- `std/core/iter.ae` — the `Iterator` trait (`next(&mut self) -> Option[i64]`),
  the `Range` struct with `impl Iterator for Range`, and the inherent
  `Range` surface (`next_value`, `remaining`, `collect_remaining`) that
  delegates to the same cursor.
- `std/std/sync/chan.ae` — `Chan[bool]` and `Chan[f64]` wrappers over the i64
  channel primitive. f64 payloads cross as exact IEEE-754 bit patterns through
  `std/std/sync/bits.ae` (`f64_to_bits`/`bits_to_f64`), pinned by
  `tests/run/chan_f64.ae`.
- `std/std/sync/mutex.ae` — the typed `Mutex[T]` value+lock facade for `i64`,
  `bool` and `f64`: one process-lifetime `shared[i64]` value box plus the OS
  mutex handle, with `mutex_i64_new`/`mutex_bool_new`/`mutex_f64_new` and the
  matching `_get`/`_set` free functions (f64 uses the exact bit transport),
  pinned by `tests/run/mutex_generic.ae`. [R:stdlib.implemented-surfaces]
- `std/alloc/set.ae` — `Set[T]` over the string-keyed map: `SetElement`
  codecs for `string` and `i64`, `set_new`, `set_insert`, `set_contains`,
  `set_remove`, `set_len`, `set_is_empty` and `set_values` (canonical key
  strings in byte order). The map's only key type is `string`, so these are
  the supported element forms; insert/remove are value-threaded
  (`let next = set_insert(old, value); old = next;`), pinned by
  `tests/run/set_surface.ae`.
- `std/alloc/deque.ae` — the generic deque surface over the language vector:
  `deque_new`, `deque_push_back`, `deque_push_front`, `deque_pop_back`,
  `deque_pop_front`, `deque_len` and `deque_is_empty`. The deque value is a
  `Vec[T]` because a generic struct field cannot yet own `vec[T]`; mutation is
  value-threaded and the pops discard the removed element (like the `pop`
  builtin), pinned by `tests/run/deque_surface.ae`.
- `std/core/iter.ae` — extended adapters: `Indexed[T]`/`IndexedStr` with
  `iter_enumerate[T]`/`iter_enumerate_str`, `iter_fold[T]`/`iter_fold_str`,
  `iter_collect[T]`, `iter_zip[T]`/`iter_zip_str` and `iter_chain[T]`. The
  generic element forms cover Copy elements; the `_str` forms cover
  view-bound string elements, pinned by `tests/run/iter_extended.ae`.
- `std/std/io/writer.ae` — the `Write` trait implemented by `Stdout` and the
  appending `FileWriter`, plus `write_string` dispatch and the file-backed
  `BufWriter` (`buf_writer_new`, `buf_writer_write`, `buf_writer_len`,
  `buf_writer_is_empty`, `buf_writer_flush`). There is no stderr runtime
  primitive, so no stderr sink is declared; pinned by `tests/run/io_writer.ae`.
- `std/std/time.ae` — `SystemTime` (`system_time_now`,
  `system_time_unix_millis`, `system_time_unix_seconds`,
  `system_time_elapsed_millis`) over the wall clock, pinned by
  `tests/run/system_time.ae`.
- `std/std/sync/once.ae` — `Once` over one process-lifetime `shared[i64]`
  state word plus the OS mutex (`once_new`, `once_call`, `once_is_done`);
  pinned by `tests/run/sync_once.ae`.
- `std/std/env.ae` — `env_get` (the `env` builtin's `ReadResult` passed
  through unchanged), `env_or` (the value, or the fallback when the builtin
  reports an error; an existing-but-empty variable still yields `""`), and
  the process-wide context wrappers `program_args` (the `args` builtin;
  `std::process.argv` is the same builtin under the process module),
  `current_dir` (the `cwd` builtin) and `change_dir` (the `set_cwd` builtin).
  The builtin spellings `env`, `args`, `cwd` and `set_cwd` are reserved, so
  the hosted names differ. There is no `env_set`: the runtime has no setter
  (docs/current-language.md), so the module deliberately has none. Error text
  is the builtin's, not a module-level rewrite; the interpreter currently
  spells a missing variable differently from the compiled runtime, and the
  wrapper passes each backend's text through. Pinned by
  `tests/run/env_module_surface.ae`.
- `std/std/thread.ae` — not implemented. `spawn` returns a compiler-internal
  `Thread#N` handle type with no source spelling, and a function-value
  parameter cannot accept a capturing closure, so a library wrapper cannot
  declare either the handle it would return or the callable it would accept
  without compiler changes. The `spawn`/`wait` builtins remain the surface.
- `std/std/sync/rwlock.ae` — not implemented. The runtime exposes only an OS
  mutex (blocking lock/unlock, no try-lock or timed lock), process-lifetime
  shared/atomic cells and the channel primitive; there is no reader count,
  condition variable, semaphore or wakeup broadcast. A spin-based
  reader/writer protocol over `cell_cas` would not be a bounded-wait surface,
  and an exclusive `Mutex[T]` would fake reader-writer semantics. `Mutex[T]`
  remains the exclusive-lock surface for 1.0.

## 5. Acceptance Criteria

| From | Criterion |
|---|---|
| M1.10 | `Vec[T]`, `String`, `Map[K, V]`, `Set[T]`, `Option`, `Result` implemented in the language itself; `vec[f64]`, `strvec_new`, `f64map_new` etc. removed with aliases in place; runtime retains only type-agnostic primitives |
| M1.11 | Unified `Result[T, E]`, `std::Error` trait, `.context()`; all nine result enum families gone from the compiler; every `examples/` program migrated |
| M3.1 | `core`/`alloc`/`std` layered per §2 with doc comments and doc tests; `ae doc` generates from them |
| M3.3 | `json` (derived), `csv`, `regex`, `log`, `rand`, `time` benchmarked against the Go standard library |

## 6. Test Matrix (per slice)

| # | Case | Expected |
|---|---|---|
| S1 | A migrated built-in and its deprecated alias produce identical output on the shared corpus | Byte-identical stdout, same exit codes |
| S2 | A deprecated alias compiles | Warning naming the replacement, not an error |
| S3 | A removed (post-grace) alias | Rejected with the `mark it 'pub'`-class clarity — an unknown-name diagnostic suggesting the stdlib path |
| S4 | Generic container over a user struct: `Vec[Point]` push/pop/iterate/sort | Runs; no per-type compiler support was added |
| S5 | `Map[K, V]` with a generic key type through `Hash`/`Eq` bounds | Runs |
| S6 | `m.entry(k).or_insert(0) += 1` histogram (plan §2.3 shape) | Runs; single lookup |
| S7 | `Result[T, E]` propagated through `?` across module boundaries | Compiles; no family restriction |
| S8 | `core` layer compiles with no allocator linked (empty program artifact within budget) | Artifact size report |
| S9 | Doc comments on every public stdlib item; `ae doc` renders them | Generated doc tree |
| S10 | Doc tests run under `ae test` | Pass on both platforms |
