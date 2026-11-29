# ADR-0246: Generated program functions are `used` so gcc splits recursion

- Status: Accepted
- Date: 2026-11-29
- Associated Milestone: M5.1 (C backend codegen quality), Charter §2 Goal 2

## Context

Program functions are emitted with internal linkage (`static`) so that the C
text of two compiled programs can be combined without symbol collisions; the
compile-isolation test asserts the ID names never leak between programs. With
gcc 16.2 at `-O2`, a `static` function with a single call site is inlined into
that caller, and the recursive copy that remains allocates a different — and
measurably worse — frame: on `fib(40)` the body spills and reloads across every
recursive call (0.340 s), while the same body as a standalone symbol gets
callee-saved registers through gcc's partial-inlining split (0.199 s). The
difference is 41% on a call-only workload, i.e. on exactly the shape the
charter's performance goal measures.

Dropping `static` reproduces the fast codegen but sacrifices compile
isolation: two programs' `ae_fn_0` would collide at link time.

## Decision

Emit `AE_USED static <ret> ae_fn_N(...)` for program functions, where
`AE_USED` is `__attribute__((used))` under GCC and Clang and expands to
nothing elsewhere. The attribute forces the definition and its symbol to exist
without changing linkage, which is what stops gcc from folding the function
into its single caller. `#[no_mangle]` exposures keep external linkage and are
not annotated.

## Consequences

- `fib(40)`: 0.340 s → 0.199 s on identical generated C. The other benchmark
  workloads are flat within run-to-run noise (map −1.9%, text +0.6%,
  textlazy −4.1%, sum +5.8% of a 5 ms run). Evidence:
  `bench/reports/2026-11-29-windows-used-recursion.md`.
- Functions gcc would delete as unused are now emitted: two unused one-line
  functions add 72 bytes to the executable.
- Internal linkage is unchanged, so compile isolation still holds and the
  existing test keeps passing.
- The attribute is a codegen hint: a C compiler without it (MSVC) keeps the
  previous codegen rather than failing.

## Alternatives considered

- **External linkage** (drop `static`): the same 0.200 s, but `ae_fn_N`
  becomes a global symbol and two programs can no longer be combined.
- **`__attribute__((externally_visible))`**: gcc ignores it on static objects
  (`-Wattributes: have effect only on public objects`); measured at the
  baseline speed.
- **`__attribute__((noinline))`**: blocks the partial-inlining split that is
  the entire win.
- **`-fno-partial-inlining`**: reproduces the slow baseline and confirms the
  mechanism is the inliner's decision, not the attribute's own effect.
