# ADR-0268: Native plugin host

- Status: Implemented (POSIX pure C isolation; legacy and Windows in-process)
- Date: 2026-12-15
- Associated Milestone: agent extension surface

## Context

`dyn Trait` solves in-process polymorphism only for implementations compiled
into the same ae program. A third-party integrator cannot ship an already-built
shared library and register it as a trait implementation. The agent host needs a
small native extension surface that can load a dynamic library, call an exported
function, and unload it without exposing compiler-generated vtables or Rust/C
runtime layouts.

## Decision

The host exposes three builtins and one owning std wrapper:

- `plugin_open(path: &string) -> i64` loads a shared library and returns an
  opaque handle.
- `plugin_call(handle: i64, symbol: &string, input: &string) -> string` resolves
  one exported symbol and calls it.
- `plugin_close(handle: i64) -> i64` releases the library; closing an invalid
  or already-closed handle is a no-op.
- `std/std/plugin.ae` wraps them in `Plugin`: `plugin_load(path) -> Plugin`,
  `Plugin.call(symbol, input)`, `Plugin.close`, and `Drop`.

Every exported entry has the C ABI:

```c
const char *entry(const char *input);
```

`entry` is the conventional symbol name; `plugin_call` accepts another symbol
name, and the test plugin exports `ae_echo`. The host copies the ae input into a
NUL-terminated buffer for the call, copies the returned bytes into an ae string
immediately, and then releases the input buffer. The plugin must not retain the
input pointer after the call. A NULL return is treated as the empty string.

On POSIX, the pure C runtime re-executes the host executable with
`--ae-plugin-worker` and a pair of private pipes. The worker loads the library,
forwards copied NUL-terminated requests, and returns a copied result. The
generated `main` checks the private worker argument before entering user code,
so worker startup cannot recurse into the program's own entry point. Parent and
worker use length-prefixed messages; the worker redirects stdout and stderr to
`/dev/null`.

A call waits for a response up to `AE_PLUGIN_TIMEOUT_MS` (default 30000 ms,
maximum 3600000 ms). A worker that exits, crashes or exceeds the deadline is
terminated; the call site reports `plugin_call: the isolated worker terminated
or timed out` and the host exits through the normal diagnostic path. The
worker process is also terminated by the registered host-exit cleanup, so a
normal process exit does not leave an orphan behind.

Plugins may export these optional lifecycle symbols:

```c
int ae_plugin_abi_version(void);   /* must return 1 when present */
int ae_plugin_init(const char *input); /* 0 means initialized */
void ae_plugin_shutdown(void);
```

The worker checks the ABI version before initialization and calls shutdown on
EOF or an explicit close. A missing lifecycle symbol keeps the original
single-function ABI. The lifecycle callbacks currently run only in the POSIX
worker.

The host permits 32 loaded libraries and rejects results longer than 16 MiB. A
bounded length probe stops after 16 MiB plus one byte, so an unterminated
buffer is rejected without scanning the whole address space; an embedded NUL
still truncates the result. A missing library, missing export, closed handle at
`plugin_call`, or oversized result traps at the call site.

## Evidence

- `tests/plugin/echo_plugin.c` exports `ae_echo`, and
  `tests/plugin/plugin_host.ae` loads it, calls it twice, closes it, and prints
  `echo:hello` and `echo:pi`.
- The legacy compiler runtime and the pure C runtime both implement the loader,
  symbol lookup and copy boundary.
- `tests/plugin/fault_plugin.c` and `fault_host.ae` exercise an isolated
   segfault and a sleeping entry. The host returns status 1 with the worker
   termination diagnostic; the sleeping case is stopped at the configured
   100 ms deadline instead of blocking the test process.
- `tests/plugin_host.rs` compiles both plugins and runs the successful call,
  crash and timeout cases as part of `cargo test --workspace` on Unix.

## Consequences

- A plugin can be built in C, Rust with `extern "C"`, or another language that
  matches the C ABI, without rebuilding the ae compiler or emitting an ae
  vtable.
- The ABI boundary is one pointer-in/pointer-out UTF-8 call, so it can cross
  compiler-version changes more cheaply than a structured object ABI.
- Loading a library is an explicit open/close lifetime; the wrapper closes it
  on `Drop`.
- A handle is a process-global slot rather than a heap object, so a library can
  be unloaded deterministically without adding a new owned runtime type.

## Boundaries

- The interpreter has no native loader; plugin calls are available on the
  compiled C backends only.
- POSIX pure C isolates crash and timeout failures; Windows and the legacy
  in-process loader still run the library in the host process. A Windows
  worker path needs native `CreateProcess`/handle-transfer verification before
  it can be claimed as equivalent.
- The ABI is not a sandbox. A loaded library runs with the host's privileges;
  signature verification, filesystem/network capability restrictions,
  per-call memory limits and deterministic recovery after a failed call are
  separate work. A failed call currently terminates the hosting program through
  `ae_fail_at`; there is no catchable plugin error value yet.
- Plugin table changes are serialized by the host, and a call holds the table
  lock through the exported entry. A close therefore waits for an in-flight
  call and cannot unload the library underneath it.
- The entry point cannot receive ae structs, trait objects, ownership handles or
  callbacks. Structured data is encoded as UTF-8 text by the caller.
- Return-buffer allocation and ownership stay inside the plugin; the host copies
  the bytes immediately. A plugin that needs a configurable allocator or binary
  payload requires a later ABI decision.
- The `dyn Trait` vtable layout remains a compiler implementation detail and is
  not an external plugin ABI.
