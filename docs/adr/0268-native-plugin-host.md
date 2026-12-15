# ADR-0268: Native plugin host

- Status: Implemented (legacy and pure C backends)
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

- The interpreter has no native loader; plugin calls are available on the two
  compiled C backends only.
- The ABI is not a sandbox. A loaded library runs in the host process with the
  host's privileges; signature verification, resource limits, crash isolation
  and capability restrictions are separate work.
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
