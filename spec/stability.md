# Stability and the 1.0 compatibility promise

Status: 1.0.2 released (2026-12-02; ultimate polished patch, stable surface
unchanged).
ADR-0248 is the normative scope decision;
`docs/stabilization/breaking-changes.md` is the working inventory behind it.

## 1. What 1.0 promises

1.0 freezes the **user-visible surface**: accepted syntax and its meaning, type
and ownership rules, the public standard-library API, `ae.toml`/`ae.lock`, and
the CLI contract (commands, exit codes, stdout/stderr shape, diagnostics). An
accepted 1.0 program keeps compiling and behaving the same way for the life of
the 1.0 line, except through a new edition with a migration path.

Breaking changes are: changing accepted syntax or the meaning of an accepted
program; removing or renaming a stable std item; changing `ae.toml`/`ae.lock`
or CLI exit codes; changing `ae fmt` output. Not breaking are: fixing a
soundness bug; accepting previously rejected programs; improving inference
diagnostics; adding lints or new std items; and backend, cache or performance
changes that keep observable behavior identical.

## 2. Frozen language rules

### 2.1 Editions and spelling

- `edition = "0.1"` and `"0.2"` keep the lowercase container spellings and
  print a deprecation warning; `edition = "2026"` requires `Vec[T]`,
  `Map[K, V]`, `Vec[...]` literals and the other canonical spellings.
- `ae fix --migrate` rewrites an old package to the 2026 spelling and is
  idempotent. A 2026 package may consume a 0.x dependency; each source file is
  parsed under its own package's edition.
- The reserved words `async`, `await`, `yield`, `macro`, `where`, `dyn` and
  `type` stay reserved at every name site. Reserving more words later is a
  breaking change; using one of these as an identifier is not accepted.

### 2.2 Values and containers

- Scalars: the integer widths `i8`…`i64`, `u8`…`u64`, `isize`/`usize`,
  `f32`/`f64`, `bool`, `char`, and `()`. Integer arithmetic traps on overflow
  and division by zero; `as` truncates two's complement; shifts check their
  count.
- Owned values: `string` (a byte container), `Vec[T]`, `Map[K, V]`, fixed
  arrays, structs and enums. `String` is the text spelling for `string`;
  character operations check UTF-8 at their boundaries.
- `Bytes` is the nominal byte-buffer struct in `std/alloc/bytes.ae`
  (`Bytes { data: Vec[u8] }`). It is distinct from both `String` and a bare
  `Vec[u8]`; text crosses through `bytes_from_text` and the UTF-8-validating
  `bytes_to_string`.
- `Vec[T]`/`Map[K, V]` are generic containers with the language's built-in
  storage and indexing; `&[T]`/`&mut [T]` are the read-only and exclusive
  slice borrows.

### 2.3 Ownership, moves and partial places

- Values move by default; `Copy` values copy. Releases run in reverse
  declaration order. A borrow cannot escape the call or frame that created it.
- A local struct with no `Drop` implementation permits moving one owned field
  at a time, including a nested field path (`a.b.field`), into a new binding or
  a `return`. Only that field is forfeited; disjoint `Copy` fields stay
  readable and the remaining fields release exactly once at scope exit.
- A local vector permits moving one owned element (`let x = v[i]`). The vector
  keeps its length and its other elements; the moved slot is zeroed so the
  vector's release does not double-free it. Reading or moving a moved constant
  index is rejected, and a dynamic-index read after an element move is
  rejected because it cannot be proven disjoint.
- Moving a field out of a borrowed or `&mut` receiver, a field of a struct
  with a `Drop` implementation, or an element through an unproven dynamic
  index stays rejected. These rejections are part of the 1.0 rule.
- Moving the whole source while a field is moved is rejected; a partially
  moved place cannot be passed by value, overwritten or lent as a whole.

### 2.4 Closures and function values

- A closure literal compiles to an ordinary function plus, when it captures
  and escapes the frame, an anonymous environment struct that owns its
  captures. `Fn`/`FnMut`/`FnOnce` bounds, generic storage and `-> impl Fn*`
  returns use that environment model.
- A closure that borrows a local from the returning frame cannot escape;
  `fn(..)` values never capture. Direct calls splice the captures at the call
  site, so a local closure has no hidden allocation.
- Mutation of a captured container or field remains rejected; a value capture
  moves the outer variable on the first call. These rules are frozen.

### 2.5 Traits, generics and iteration

- Generics are monomorphized. Constraints are the built-in `Add`/`Eq`/`Ord`/
  `Copy` families and user traits; generic dispatch is static. `dyn Trait`
  values use a compiler-generated owned trait-object ABI (ADR-0263): a
  vtable pointer, a payload pointer and a drop thunk, with one indirection
  per dynamic call.
- Traits may declare methods with a receiver spelled `self`, `&self` or
  `&mut self`; trait methods borrow and mutate through the same rules as
  inherent methods.
- The `Iterator` protocol is `fn next(&mut self) -> Option[i64]`. `Range`
  implements it, and `for x in iterator` desugars to repeated
  `Iterator::next(&mut iterator)` calls for any struct with that impl. The
  inherent `next_value`/`remaining`/`collect_remaining` methods on `Range`
  remain the concrete convenience surface.
- Vector/array/slice/token `for` forms keep their existing statement lowering.
  A generic `dyn Iterator` object and arbitrary adapter chaining are additive
  1.x work; they do not change the meaning of a 1.0 `for` loop.

### 2.6 Concurrency

- `spawn`/`wait`, bounded and rendezvous channels with `select`, atomic cells,
  shared boxes, mutex guards, scoped tasks and the worker pool are the frozen
  runtime surface.
- The canonical spellings are `Chan[i64|bool|f64]`,
  `Arc[i64|bool|f64|atomic]` and `Mutex[i64|bool|f64]`; `f64` crosses channels
  and mutexes as its exact IEEE-754 bit pattern. These handles are
  copy-semantics values with process-lifetime state.
- 1.0 has no implied `Send`/`Sync` bound: thread safety is checked by the
  owned-value move at the spawn boundary. A future explicit `Send`/`Sync`
  bound must not add an implied bound to an existing signature. Arbitrary
  owned payloads for `Chan[T]`/`Arc[T]`/`Mutex[T]` are additive 1.x work.

### 2.7 Errors

- `Option[T]` and `Result[T, E]` are the prelude algebraic types; the nine
  preset `*Result` enums remain the stable shape-compatible aliases for the
  `Result[payload, string]` family. `?` propagates a result to the enclosing
  function and releases live locals exactly once on the error path.
- `?` requires matching `Ok` payloads. The error side may be the same type,
  provide a compatible `TargetError::from(source_error) -> TargetError`
  inherent function or `From` trait implementation, or convert
  `Result[T, string]` into `Result[T, ErrorContext]`; the built-in conversion
  stores code 0, the original error text as `message`, and the current function
  name as `context`. Error-type differences without a converter remain compile
  errors.
- A `match` over an enum is exhaustive; a non-exhaustive match is a compile
  error naming the uncovered variant.

## 3. Frozen standard-library surface

The stable 1.0 set is listed with status and follow-ups in
`docs/stabilization/std-api-review.md`. It includes `std/alloc`'s `Bytes`,
`Allocator` and the container records; `std/core`'s `Duration`, UTF-8
validator, parse/INI/format helpers and iterator adapters; `std/std`'s
`fs`/`path`/`process`/`io`/`time` surfaces, including `ByteReader`,
`BufReader`, `SystemTime`, `Set[T]`, the vector-backed `Deque[T]` helpers,
`Write`/`BufWriter`, `Once`, `Arc`, `Mutex`, `Chan` wrappers and task
executor/pool wrappers; and `std/net`'s blocking TCP/UDP surfaces.

Adding a new std item is not breaking. A module marked `unstable` or `internal`
in the review is not part of the promise and may change or move. `Box`/`Rc`,
the HTTP application layer, CSV/JSON/regex helpers and the prototype
`std/core` files are explicitly outside the 1.0 stable set.

### 3.1 Additive runtime and host surfaces

The following additions keep existing stable signatures unchanged:

- `std/std/term_event.ae` incrementally parses keys, mouse reports, UTF-8 and
  bracketed paste, observes POSIX/Windows resize events and decodes OSC 52
  clipboard responses. `unicode_width.ae` keeps emoji clusters and grapheme
  boundaries atomic during wrapping. Raw-mode recovery and resize hooks use
  the pure C runtime; legacy builds retain parsing and layout helpers.
- `std/std/mcp_http.ae`, `mcp_server.ae` and `json_rpc.ae` form incremental
  Streamable HTTP, MCP line-session and bidirectional JSON-RPC surfaces,
  including numeric/string ids, server-initiated requests and cancellation;
  TLS transport requires the pure C backend.
- `std/std/log_file.ae` appends validated JSONL records with locking and
  rotation; `fs_atomic.ae` replaces through a cross-process lock and durable
  rename. `fs_lock.ae` reports generation-checked handles and distinct failure
  codes.
- `std/std/io_cancel.ae`, `CancelWait` and `event_loop.ae` unify process, TCP
  and TLS readiness, timers and one cancellation token. Deadline arithmetic
  uses a monotonic clock. The loop is a cooperative readiness scheduler, not
  an OS reactor.
- `AE_BACKTRACE=1` adds crash diagnostics on stderr for the pure C backend,
  including worker-thread failures, and does not alter exit status or normal
  output. On POSIX the runtime resolves frames through `addr2line` when the
  binary carries debug info, printing `file:line (symbol+offset)`; a stripped
  binary falls back to module offsets. The legacy backend does not implement
  it.
- The pure C runtime restores terminal raw mode on normal and signal exits,
  verifies TLS peer identity, uses bounded child-output queues and process
  groups, and implements Windows pipes/ConPTY. POSIX behavior is exercised in
  the corpus; the Windows process, ConPTY and terminal branches are
  cross-compiled and require native Windows runtime verification before a
  cross-platform compatibility claim.

The native plugin host is available through `std/std/plugin.ae`, `plugin_open`,
`plugin_call` and `plugin_close`. Its external ABI is
`const char *entry(const char *input)`; each export is selected by the
`plugin_call` symbol argument. Plugin loading and calls trap on failure, cap a
result at 16 MiB, and run in-process without isolation. The ABI is not a stable
cross-compiler object interface beyond the C string signature. The host
serializes plugin table changes so a close cannot unload a library while a call
is in flight. The interpreter has no native loader, so the surface is limited
to the compiled C backends. The three `plugin_*` builtin names are reserved.

## 4. Package format and CLI

- `ae.toml` v1 reads `[package]`, `[dependencies]`, `[dev-dependencies]` and
  `[target.<selector>]`; unknown keys are ignored for forward compatibility,
  and a malformed value is a diagnostic. `[dev-dependencies]` join the graph
  only for `ae test`.
- `ae.lock` v1 is the deterministic, SHA-256-verified lock format described in
  `spec/lockfile.md`. Local-directory and plain-`http://` static registries are
  the 1.0 transport; MVS selects the minimum satisfying version; locked builds
  read the verified cache. `--offline` never opens a socket and fails closed
  when a pinned archive is missing.
- The stable CLI verbs and exit codes are frozen by `spec/cli.md`. `emit-*`,
  `bindgen`, `release`, `explain` and timing/render output are tooling surfaces
  outside the language promise.

## 5. What is not frozen

Diagnostic wording and diagnostic-code text outside the conformance cases;
`emit-*` dumps and timing lines; performance, codegen shape and the default
backend; the compiler's internal IRs and caches; the self-hosting compiler
tree; and the implementation of the deprecated aliases. Adding a std item,
accepting a previously rejected program, or fixing a soundness bug is not a
breaking change.

## 6. Change control

A breaking change requires a new edition plus a migration path and a new
conformance case id; a conformance case may never be edited to accept a
different observable outcome. The release train, the observation window
(waived by the maintainer for 1.0.0), API-diff gate and downstream corpus are
described in `docs/release-train.md`. The 1.0 tag was created after the release
gates passed.
