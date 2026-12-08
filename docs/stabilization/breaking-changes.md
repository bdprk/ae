# Breaking-change inventory (S1.A.2)

> Status 2026-12-02: **1.0.2 is released** (tags `v1.0.0`/`v1.0.1`/`v1.0.2`; 1.0.2 is the ultimate polished patch). All B1–B10 public surfaces are implemented and pinned; S2 rule-level traceability is green (118 rules, 91 fixtures) and the S4 audit is reconciled. The 0.9.x rehearsal has run locally on Windows x86-64 (see [release-train.md](../release-train.md#09x-rehearsal)); the maintainer waived the six-week observation window and the tag-time release gates are green. Additive forms called out as 1.x only accept more programs and cannot break a 1.0 user; they must not be mistaken for missing 1.0 surface.

> Source: the 1.0 roadmap (`ae-1.0-roadmap.md`, decisions D1–D4) and the active
> language specification. Historical process records are archived outside the
> repository; this file is the current compatibility inventory.

## The judgment rule

A change must land **before 1.0** if and only if doing it after 1.0 would force
an existing user to change code: a syntax/spelling change, a type/ownership rule
change, a std public-API change, an `ae.toml`/`ae.lock` format change, or a CLI
contract change. Everything that only changes the implementation (backends,
caches, evidence quality on a second platform) moves to 1.x — it cannot break a
user program.

## Summary

| Item | Gap | Category | 1.0? | Why |
|---|---|---|---|---|
| M1.2.06 | P2.5 | type rules (inference completeness) | **yes** | relaxed inference changes the legal-program set |
| M1.4.04 | P2.3 | type rules (closures are zero-storage) | 1.x | lifting "closures cannot be returned" only *adds* programs; no user code changes |
| M2.2.04 | P3.3 | ownership (partial moves) | **yes** | lifting "fields never move" changes the model users code against |
| M2.2.05 | P3.3 | ownership (drop flags) | **yes** | follows M2.2.04 |
| M3.1.02 | P4.1 | implementation (allocator trait is C-only) | 1.x | the CLI-visible contract (`AE_ALLOC_LIMIT`) already exists |
| M3.1.05 | P4.3 | std API / type (String vs Bytes) | **yes** | D2: 1.0 splits `Bytes` from `String` |
| M3.1.07 | P4.4 | syntax/semantics (Iterator) | **yes** | `for` desugaring must freeze |
| M3.2.01/02 | P4.3 | std API (byte streams/readers) | **yes** | reader API is std surface |
| M3.2.03 | P4.3 | implementation + evidence | 1.x | whole-file API exists; partial writes are internal |
| M3.2.05 | P4.3 | std API (clocks) | **yes** | `Instant`/clock API is std surface |
| M3.3.04 | P4.5 | package resolution | **yes** | MVS solver output is user-visible |
| M3.3.06 | P4.5 | package resolution (offline/vendor) | **yes** | CLI/build contract |
| M4.1.03 | P5.1 | std API (Mutex/guard) | **yes** | lock API freezes |
| M4.1.05 | P5.1 | std API (shared/Arc) | **yes** | Arc semantics freezes |
| M4.2.01–07 | P5.2 | implementation + evidence | 1.x | task executor semantics are documented; changes stay internal |
| M4.3.01–06 | P5.1 | type rules + API (Chan[T]) | **yes** | `chan` is `i64`-only today; genericizing is a type change |
| M5.3.04 | P6.4 | implementation (cache granularity) | 1.x | no user-visible contract |

Count: **16 must-fix before 1.0**, **13 move to 1.x** (29 total; M3.2.01/02
counted together, M4.2.* seven items, M4.3.* six items, M5.3.04 one).

## 1.0-blocking entries (current → target → corpus → migration)

### B1. P2.4 container spelling: `vec[T]` → `Vec[T]`, `map[K,V]` → `Map[K,V]`
- **Current:** the canonical `Vec[T]`/`Map[K, V]` spellings are accepted in every type position and `Vec[...]` literals; 0.x editions still accept the lowercase source spellings with a deprecation warning, and edition 2026 requires the canonical forms.
- **Target:** `Vec[T]`/`Map[K,V]` (and `[T; N]`, `&[T]`) as the 1.0 spelling; lowercase forms remain only in `edition = "0.x"`.
- **Corpus:** `vec[` appears 173 times in 58 files; `map[` appears 34 times in 17 files (tests/run + examples + std).
- **Migration:** edition `2026` accepts only the new spelling; `ae fix --migrate` rewrites `vec[`→`Vec[`, `map[`→`Map[` and inserts the edition line. Old editions keep the lowercase spelling (deprecation warning), so the corpus can migrate in batches.
- **Rung 1 landed (2026-12-01):** the compiler and resolver accept `Vec[T]` and `Map[K, V]` in type positions (parameters, borrows, local annotations) as aliases of the lowercase families; fixture `tests/run/container_spellings.ae` is byte-identical on both backends. Still open: canonical printing, edition gating (2026-only new spelling) and the `ae fix --migrate` rewrite.
- **Rung 2 landed (2026-12-01):** diagnostics and MIR/tree dumps print the canonical `Vec[T]`/`Map[K, V]` spellings (`TypeDisplay`), so a lowercase source now reports `argument must be Vec[i64], found &Vec[string]`. The old lowercase source spelling still parses in every edition; remaining: edition gating (2026-only new spelling) and the `ae fix --migrate` rewrite.
- **Rung 3 landed (2026-12-01):** edition gating and migration. Every package records its edition in `PackageImports`; `edition = "2026"` rejects the lowercase `vec`/`map` tokens and accepts `Vec[...]` literals, while a 0.2 dependency in the same build keeps its own grammar. `ae fix --migrate <package>` rewrites `vec`→`Vec` and type-position `map[...]`→`Map[...]` token-wise (never a variable named `map`), pins the manifest to edition 2026, and is idempotent (`no changes` on the second run). The 0.x deprecation warning now lands too: a legacy package that still uses `vec`/`map[...]` prints one `ae: warning:` per source file pointing at `Vec[T]`/`Map[K, V]` and edition 2026. Remaining: the corpus-wide migration itself.
- **Rung 4 landed (2026-12-07):** spelling parity for inference and the layout queries. Generic call inference, the `Vec[T]` return-type precompute and `c_size_of`/`c_align_of` now read the type spelling string through one helper (`crates/ae-compiler/src/frontend/spelling.rs`), so `Vec[T]`/`Map[K, V]` and `vec[T]`/`map[K, V]` infer identically. Before this, an edition-2026 source — which cannot write the lowercase form — was forced to spell every type argument explicitly (`head(&v)` on `fn head[T](v: &Vec[T])` reported "write its type arguments", while `&vec[T]` inferred). Fixture `tests/run/container_spelling_inference.ae` pins `Vec[T]`, `&Vec[T]` and `&Map[K, V]` inference plus `c_size_of[Vec[i64]]()` = 48/8 and `c_size_of[Map[string, i64]]()` = 40/8 across legacy, pure, release and interp. Still open: container pointer retags (both spellings reject a stack value today).
- **Rung 5 landed (2026-12-08):** field-path borrow inference. Generic call inference now resolves `&obj.field` (and nested `&obj.inner.items`) through the base struct before reading the container family, so `head(&h.items)` on `fn head[T](v: &Vec[T])` infers exactly like `head(&items)`; the same holds for `&Map[K, V]`, `&mut Map[K, V]`, `&vec[T]`/`&map[K, V]` and composite generic declarations. Fixture `tests/run/field_borrow_inference.ae` pins direct, nested and lowercase field paths across legacy, pure, release and interp. Container pointer retags remain open.

### B2. P2.5 inference completeness
- **Current:** return-only generic calls infer through a typed binding; an empty `Vec[]` passed to a `Vec[T]` parameter now takes `T` from the parameter; empty `vec[]` in a bare local still requires an annotation (or a later `push`).
- **Target:** bidirectional inference through nested expressions; the rejection becomes an annotation requirement.
- **Corpus:** no existing accepted program changes; rejected programs may become accepted.
- **Migration:** none needed (relaxation).
- **1.0 surface complete (2026-12-01):** empty `Vec[]` inference is implemented for arguments, returns, assignments, struct fields and enum payloads; deeper nested inference is an additive 1.x improvement.
- **Rung landed (2026-12-01):** `empty_vec_inference.ae` pins argument inference, `empty_vec_return.ae` return inference `empty_vec_assign.ae` assignment inference, `empty_vec_field.ae` struct-field inference and `empty_vec_payload.ae` enum-payload inference for `Vec[string]`/`Vec[i64]` on legacy, `--pure` and `--interp`.

### B3. P2.3 closures: storable/returnable `Fn` values
- **Current:** closures passed to `F: Fn*` bounds, stored in generic structs, or returned as `-> impl Fn*` materialize anonymous closure-environment structs that own their captures; escaping frame borrows are rejected; `fn(..)` values are non-capturing.
- **Target:** freeze this implemented model as the 1.0 rule.
- **Decision (2026-12-01, ADR-0249):** the environment-struct model is the 1.0 closure storage rule; M1.4.04 is implemented on both backends. No migration; the escaping-borrow rejection stays.

### B4. P3.3 ownership: partial moves and per-field drop flags
- **Current:** a local struct's owned fields can be moved out one at a time (`let s = p.field;`) when the struct tree has no Drop impl; a nested path through owned inline structs (`let s = a.b.c;`) and a return-position move (`return p.field;` / `return a.b.c;`) work under the same rule. Disjoint Copy fields remain readable after the move; a return-position move transfers the leaf to the caller and releases the source's remaining fields at return. A local vector's owned element can be moved out too (`let x = v[i];` for a string, nested vector or owned struct), leaving the vector's length and other elements valid and forfeiting only that slot; a Copy element stays a copy/read. Borrowed receivers, Drop-impl struct levels, other field moves and dynamic-index reads after an element move stay rejected, and drop flags remain whole-value.
- **Target:** partial move + per-field drop flags as specified in `docs/resource-model.md`.
- **Decision (2026-12-01, ADR-0250):** field-granular move places with compile-time per-field drop manifests; rung 1 covers an owned field of a local struct on all three execution paths, rung 2 keeps disjoint Copy fields readable after the move, rung 3 allows a struct with several owned fields to move one field while the remaining owned fields release normally at scope exit, rung 4 allows moving further owned fields one at a time, and rung 5 extends the same place rule to owned vector elements of a local vector. Rung 6 (2026-12-02) extends the place to a field path: nested `a.b.c` and return-position moves land while Drop-impl struct levels and borrowed receivers remain rejected.
- **Corpus:** lifting the restriction only accepts more programs; no existing program changes behavior.
- **Migration:** none; the old restriction stays a valid style.
- **Fixture note:** `tests/run/partial_vector_element.ae` moves `v[0]` out of a local string vector, prints the binding, a disjoint element and the length (`a`, `b`, `3`) on legacy, `--pure` and `--interp`; `tests/run/partial_return_field.ae` returns an owned field from a parameter and a local (`ada`, `9`, `grace`) and `tests/run/partial_nested_field.ae` moves `o.inner.label` / `o.tag` and returns `o.inner.label` (`deep`, `2`, `1`, `outer`, `returned`) on the same three paths. `scripts/verify_generated_c.py --leak` keeps its allocation baseline on the emitted C.
- **1.0 surface complete (2026-12-02):** field-granular moves for local structs (sequential owned fields, nested paths, return position, disjoint Copy reads, field-specific forfeit) and owned element moves from local vectors are implemented; moving through Drop-impl struct levels and borrowed receivers remain rejected.

### B5. P4.3 String/Bytes split (D2)
- **Current:** `Bytes` is a nominal struct in `std/alloc/bytes.ae` (`pub struct Bytes { data: Vec[u8] }`); it is distinct from `String` (the text spelling for the byte-container `string`) and from a bare `Vec[u8]`, so neither can be mixed without an explicit conversion. `std/alloc/bytes.ae` provides the surface over that struct: `bytes_new`, `bytes_from_text`, `bytes_from_i64_vec`, `bytes_length`, `bytes_is_empty`, `bytes_byte_at`, `bytes_slice`, `bytes_as_text`, `bytes_is_utf8` and `bytes_to_string`; `std/std/fs.ae` provides `read_bytes`, `read`, a UTF-8-validating `read_to_string`, and `read_bytes_value` returning `ByteReadResult::Ok(Bytes)` (owned struct enum payloads are supported); `bytes_to_string`/`bytes_is_utf8` validate a buffer before producing text.
- **Target:** `String` is frozen as the text spelling of `string`; a separately named validated-string type, if ever added, is additive 1.x work. The nominal `Bytes` newtype is implemented and frozen.
- **Corpus:** every `read_file`/`read_file_bytes` caller and every `string` literal is affected semantically but not syntactically (String remains `string`).
- **Migration:** `ae fix --migrate` maps `read_file` → `read_file_bytes` where the value feeds byte operations; text paths keep `read_to_string`.
- **Rung landed (2026-12-01):** `bytes_string_split.ae` pins Bytes construction/slicing and the checked read face on legacy, `--pure` and `--interp`.
- **Native backing rung (2026-12-01):** `Bytes` now stores a concrete `Vec[u8]` built from the `bytes(text)` builtin (`push(v, byte as u8)`) instead of wrapping a `string`, and the new `byte_at(&self, index) -> i64` exposes one byte as an integer. `as_text` still returns the constructor's text view (a copy), and slicing keeps the byte vector and the view in step. The public constructor/method names are unchanged.
- **Compiler type rung (2026-12-02):** `Bytes` was a compiler-recognized type name mapping to `Vec[u8]` in every type position (locals, parameters, `&Bytes`, return types and enum payloads), making it a distinct compile-time type from `String`. The std wrapper struct and its inherent methods moved to the free functions above (`bytes_length`, `bytes_is_empty`, `bytes_byte_at`, `bytes_slice`, `bytes_as_text`); `bytes_to_string`/`bytes_is_utf8` validate the buffer directly. `tests/run/string_bytes_types.ae` pins `String`/`Bytes` annotations and the UTF-8 round trip; the existing `bytes_*`/`fs_read_*` fixtures are adapted to the function surface.
- **Nominal struct rung (2026-12-02):** `std/alloc/bytes.ae` now declares `pub struct Bytes { data: Vec[u8] }` and the compiler type-name alias is gone: `Bytes` resolves through the normal struct path, so it is distinct from `Vec[u8]` as well as from `String`. Constructors build the struct and push into its field; the readers take `&Bytes`. `tests/run/bytes_nominal.ae` pins construction from text and from the `Vec[i64]` reader, the byte readers and both UTF-8 outcomes; `tests/ui/bytes_not_vec.ae` and `tests/ui/bytes_not_string.ae` pin the type boundaries; `bytes_string_split.ae`, `bytes_utf8.ae`, `fs_read_alias.ae`, `fs_read_bytes_value.ae` and `string_bytes_types.ae` keep their recorded output on legacy, `--pure` and `--interp`.
- **1.0 surface complete (2026-12-02):** the nominal `Bytes` struct and the byte-buffer/UTF-8-checked surface are implemented; `String` stays the `string` spelling; a separately named validated-string type, if added, is additive 1.x work and cannot change the meaning of `String`.

### B6. P4.4 Iterator
- **Current:** `std/core/iter.ae` defines the real advancing trait `pub trait Iterator { fn next(&mut self) -> Option[i64]; }` and `Range { current, end }`; `impl Iterator for Range` advances `self.current` and returns the consumed value. The inherent `Range` surface delegates to the same implementation: `next_value(&mut self)` returns `self.next()`, `remaining(&self)` reports the count left, `collect_remaining(&mut self)` drains into `Vec[i64]`, and `range_next`/`range_collect` mirror it as free functions. `for x in iterator` over a concrete `impl Iterator` desugars to repeated `Iterator::next(&mut iterator)`; a mutable bare variable is borrowed in place and any other shape moves into a hidden mutable slot. A struct with only an inherent `next_value(&mut self)` still loops through it for compatibility. The vector/array/slice/token forms keep their statement lowering.
- **Target:** `Iterator` trait + `for` desugaring to `Iterator::next`; adapters in `core::iter`.
- **Corpus:** `for` statements are everywhere; desugaring must be behavior-identical.
- **Migration:** none for source; `for` keeps its spelling. The old by-value trait method spelling (`fn next(it: T)`) is gone from the stdlib; a user trait that deliberately declares a by-value receiver keeps working through the positional form.
- **Rung landed (2026-12-02):** trait method receivers `self`/`&self`/`&mut self` landed (ADR-0252), so the std trait is now the advancing protocol. `for x in range` lowers to `Iterator::next(&mut range)` (`for_range_trait.ae`) and a user-defined struct implementing `Iterator` works through the same path (`for_user_iterator.ae`), both byte-identical on legacy, `--pure` and `--interp`; the inherent `next_value` fallback stays pinned by `for_custom_iterator.ae`, and the inherent surface by `iterator_surface.ae`. The adapter surface (`iter_adapters.ae`, `iter_generic_adapters.ae`, `iter_string_adapters.ae`) is unchanged.
- **1.0 surface complete (2026-12-02):** concrete `impl Iterator` receivers (including `Range` and user structs) are loop sources, including a `for x in it` over a `&mut T` parameter in a bounded generic body, and the i64/string adapter surface is implemented. `dyn Iterator`/trait objects and adapter chaining remain additive 1.x work.

### B7. P5.1 concurrency types: `Chan[T]`, `Arc[T]`, `Mutex[T]`
- **Current:** the canonical spellings `Chan[T]`, `Arc[T]`, `Mutex[T]` are accepted and map onto the existing i64/copy-handle runtime families (`Chan[i64|bool|f64]` (std wrapper `std/std/sync/chan.ae`, fixtures `chan_bool.ae` and `chan_f64.ae`; f64 rides the exact IEEE-754 bit pattern through `std/std/sync/bits.ae`), `Arc[i64|bool|f64|atomic]` (std wrapper `std/std/sync/arc.ae`, fixture `arc_generic.ae`), `Mutex[i64|bool|f64|atomic]` with the typed value+lock facade in `std/std/sync/mutex.ae` (a `shared[i64]` value box plus the OS mutex handle; fixtures `mutex_wrappers.ae` and `mutex_generic.ae`)); other payloads still require the runtime widening. `shared` is process-lifetime; mutex is an OS handle.
- **Target:** freeze the canonical scalar/handle families as the 1.0 surface: `Chan[i64|bool|f64]`, `Arc[i64|bool|f64|atomic]` and `Mutex[i64|bool|f64]`. Arbitrary owned payloads and explicit `Send`/`Sync` bounds are additive 1.x work; adding them later accepts more programs and does not change a 1.0 call site.
- **Corpus:** `chan_` used in 3 files, `task_`/`scope_`/`pool_` in 4 files — small.
- **Migration:** none for 1.0 source; the canonical spellings are already accepted. A future widening may add `Chan[T]` instantiations without deprecating the scalar forms.
- **1.0 surface complete (2026-12-02):** the canonical spellings are accepted with the existing i64/copy-handle runtime families; `Chan[f64]` and the typed `Mutex[i64|bool|f64]` value+lock facade round-trip exact scalar values over the frozen primitives; widening payloads to arbitrary owned types and `Send`/`Sync` enforcement are additive 1.x work.

### B8. P4.5 package manager: MVS solver + registry + offline
- **Current:** path dependencies, local-directory registries and plain `http://` sparse-index registries work end to end: `ae publish` writes `<name>-<version>.aepkg` plus `<name>.index`, dependency tables accept `{ registry = "<dir|http URL>", version = "<range>" }`, the resolver selects the minimum satisfying version (MVS), verifies SHA-256 after download, and pins it in the lock. `ae vendor` copies path and local-registry archives for a source drop. The requirement parser accepts caret, tilde, `>=`/`>`/`<`/`<=` and exact ranges.
- **Target:** local-directory and plain-`http://` static registries, diamond MVS, `ae publish`, `ae vendor` and the exact offline contract are the 1.0 surface. `--offline` is a hard no-network mode on `check`/`build`/`run`/`test`: an unlocked `http://` registry fails with `offline mode: registry '<url>' is not cached; run ae update without --offline`, a locked build reads only the SHA-256-verified cache, a missing or tampered pinned archive fails closed, and local directory registries remain usable. HTTPS/TLS, proxies, signing, yanking and git dependencies are 1.x.
- **Corpus:** `tests/legacy/` packages and `tests/execution.rs` package fixtures.
- **Migration:** lock format gains a `version = 1` header; old locks are read and upgraded in memory.
- **Evidence (2026-12-02):** `tests/execution.rs::offline_check_rejects_unlocked_http_registry_without_connecting` uses a loopback HTTP fixture and asserts the offline diagnostic with zero accepted connections; `http_registry_dependency_is_consumed` runs a locked `--offline` build after its server is gone; `tests/package_integrity_m3307.rs` pins the missing/tampered pinned-archive failures.
- **1.0 surface complete (2026-12-02):** local and plain-HTTP static registries, `ae publish` index writing, diamond MVS, `ae vendor`, pinned cache resolution and the exact `--offline` no-network contract are implemented; HTTPS/TLS, proxies, signing, yanking and git dependencies are 1.x.

### B9. P4.1 allocator trait (language-visible `Allocator`)
- **Current:** `std/alloc/allocator.ae` declares the `Allocator` trait and ships `SystemAllocator` plus the `allocator_alloc`/`allocator_free` call surface over the `ae_std_*` C bridge; `AE_ALLOC_LIMIT` is the CLI hook.
- **Target:** trait-based dispatch for replacement allocators; `allocator_allocate[T: Allocator]`/`allocator_deallocate[T: Allocator]` now exercise it, so a replacement implements only the trait.
- **Corpus:** std only; `tests/run/allocator_trait.ae` pins the system path on both compiled backends.
- **Migration:** none (new API).
- **1.0 surface complete (2026-12-01):** the trait, `SystemAllocator`, the system allocation functions and generic `allocator_allocate[T: Allocator]`/`allocator_deallocate[T: Allocator]` dispatch are implemented; replacement allocators only implement the trait.

### B10. P4.3 clocks/readers std API
- **Current:** `std/core/time.ae` provides `Duration` (as `[derive(Copy)]` with `duration_as_millis`, `duration_is_zero`, `duration_add`/`duration_sub` normalizing nanos); `std/std/time.ae` provides wall-clock wrappers plus `Instant` (`instant_now`, `elapsed_millis`, `elapsed_seconds`); `std/std/io/reader.ae` provides the chunked `ByteReader` and the concrete `BufReader` type, both with method-shaped `read`/`read_line`/`eof` plus `reader_read_all`/`buf_reader_read_all`, and `file_reader.ae` a file cursor. The `clock_*`/`reader_*` C units remain private implementations.
- **Target:** the concrete `Instant`/`Duration`/`ByteReader`/`BufReader` surface is the 1.0 API; a generic `std::io::Read` trait object and direct-builtin deprecation warnings move to 1.x.
- **Corpus:** `tests/run/byte_streams.ae`, `timers_clock.ae`, `time_module_surface.ae`, `reader_cursor.ae`.
- **Migration:** wrappers keep working; direct builtin use warns deprecated.
- **1.0 surface complete (2026-12-01):** `Duration`/`Instant`/`ByteReader`/`BufReader` and the file cursor are implemented and pinned by fixtures on both compiled backends; the generic `std::io::Read` trait is explicitly a 1.x addition.

## 1.x entries (implementation-only or capability additions)

| Item | What stays out of 1.0 | Revisit |
|---|---|---|
| M1.4.04 | returning/storing closures | if B3 decides to lift storage |
| M3.1.02 | allocator trait beyond the C boundary | with B9 |
| M3.2.03 | partial-write evidence on every host | evidence sprint |
| M4.2.01–07 | task-executor internals | keeps behavior, not API |
| M5.3.04 | per-item incremental queries | P6.4 |
| M4.4.03 | Windows IOCP | async submission rung |
| M5.1/M5.2 | Cranelift/LLVM | backend replacement under differential gates |
| M7.2.03–09 | stage-2/3 bootstrap | engineering validation |
| M8.2.05 | three production deployments | after 1.0 |

## Method note

Corpus counts in this file are from `grep -r` over `tests/run`, `examples` and
`std` at the audit revision; update them when the audit runs again. Every
1.0-blocking entry needs an ADR and a conformance case before its slice lands
(S1.D.5: conformance cases are append-only).
