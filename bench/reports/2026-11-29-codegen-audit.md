# Codegen audit: why fib(40) and binary-trees were slow

Date: 2026-11-29 (Asia/Shanghai)
Host: Windows 10.0.26300 x64, GCC 16.2.0 (MinGW-W64 ucrt, `-std=c11 -O2`)
Sources: `bench/fib.ae`, `bench/binarytrees.ae`
Harness: Python `time.perf_counter` around `subprocess.run`, interleaved rounds,
minimum of 3–9 runs. Wall clock includes process start-up (~10 ms), so absolute
values run a little above a same-process loop.

## The reported numbers

The screenshot that started this audit listed ae at 308 ms on fib(40) and
1434 ms on binary-trees (depth 18), behind Rust (226 / 1322) and MoonBit
(158 / 392). Two separate causes turned up, and one of them was not a
performance problem at all.

## Finding 1: the default backend emitted `static` functions

GCC's partial inliner (`-fpartial-inlining`, on at `-O2`) splits a recursive
function into a fast path and a cold remainder, which peels the base cases and
removes most of the calls. **It only does this for a function the linker could
reach.** A `static` function is not split.

The legacy backend emitted every generated function as `static`. The pure
backend emitted them with external linkage. Same source, same generated body,
same call count — measured 331,160,281 calls in both instrumented builds —
and a 1.75× gap:

| build | fib(40) |
|---|---|
| legacy, functions `static` (before) | 431 ms |
| legacy, functions external (after) | **221 ms** |
| pure, functions external | 246 ms |
| pure, functions forced `static` | 438 ms |

Cross-checked by swapping only the linkage in hand-written C:

| handwritten C, identical body | fib(40) |
|---|---|
| `static int64_t fib(...)` | 401 ms |
| `int64_t fib(...)` | 236 ms |
| `static`, `-fno-partial-inlining` | 428 ms |
| external, `-fno-partial-inlining` | 433 ms |

The last two rows are the proof: the flag that enables the split is exactly the
flag that reproduces the difference, and it only matters when the function is
externally visible.

The fix is one word in `crates/ae-compiler/src/frontend/c_output.rs`: ordinary
functions are emitted with external linkage, like the pure backend already did.
The names are `ae_fn_<id>`, which no user symbol can spell, so nothing about the
program's C interface changes; `#[no_mangle]` exposures are unaffected.

## Finding 2: the pure allocator bridge added one byte per block

`ae_std_alloc` in the pure runtime called `malloc(size + 1u)`. The legacy bridge
passes `size` through unchanged, and the contract in `std/alloc/bridge.ae` says
the size is a byte count. The extra byte is invisible for strings (which allocate
`len + 1` anyway) but it moves every 24-byte node in binary-trees from the
allocator's 24-byte class into its 32-byte class. A microbenchmark of
`malloc`/`free` over 8M blocks shows the 23–24 byte classes at ~360 ms against
~425 ms for 25–32 bytes, and the benchmark pays that per node.

| build (depth 18) | time |
|---|---|
| pure, `malloc(size + 1)` | 4797 ms |
| pure, `malloc(size)` | **3804 ms** |
| Rust reference (`std::alloc`, same shape) | 4045 ms |

## What was *not* the problem

- **Overflow checks.** Removing them takes pure fib from 248 ms to 138 ms, which
  looks like a 45% win — but `rustc -O` disables overflow checks in release, so
  that comparison is not like for like. `rustc -O -C overflow-checks=yes`
  measures **347 ms**; ae's pure backend at 246 ms is already 1.4× faster than
  Rust *with the same guarantee*. The checks are not the defect, and trading them
  away for speed would be a language change, not an optimisation.
- **The shape of the emitted function.** The legacy emitter's label/goto form and
  the pure emitter's `_0.._n` local form compile to comparable assembly once the
  linkage is equal. Swapping bodies between the two runtimes moved the time by
  under 5 ms.
- **`__builtin_add_overflow`.** A single `add` plus `jo` measured *slower* here
  (256 ms vs 248 ms), because GCC already turns the portable comparison form into
  the same conditional jumps and the builtin blocks some of its own reasoning.
- **The allocation-budget atomics** in `ae_alloc_try`. Replacing the whole
  function with a bare `malloc` changed depth-18 by under 1%.
- **`-O3`.** It constant-folds `fib(40)` at compile time (17 ms) because the
  argument is a literal. That is a property of the benchmark, not of the compiler,
  and it is not a number to quote.

## Where ae stands now

Same host, same flags, minimum of interleaved runs:

| workload | before | after | Rust (`rustc -O`) | Rust + overflow checks |
|---|---|---|---|---|
| fib(40) | 431 ms | **221 ms** | 226 ms | 347 ms |
| binary-trees d18 | 4797 ms | **3804 ms** | 4045 ms | — |

Both numbers now beat the Rust reference on this host, and fib beats it while
keeping the overflow guarantee Rust drops.

## Reproducing

```sh
ae build bench/fib.ae -o fib.exe --release
ae build bench/binarytrees.ae -o bt.exe --release --pure
```

`bench/fib.ae` is new in this change; `bench/binarytrees.ae` already existed and
is unchanged. For a fair binary-trees comparison at the depth the screenshot
used, set `max_depth` to 18.

## Follow-ups worth doing

- The pure backend should keep the `static` question in mind: it is external
  today by accident of history, and the measurement above says that accident is
  worth 2× on recursive code. A comment in `emit_fn_decl` now records why.
- `ae_alloc_try`'s budget accounting is ~1% on an allocation-heavy benchmark;
  not worth optimising, but it does mean the "allocator overhead" theory is
  ruled out for future work.
- Deeper wins on binary-trees are in the allocator itself (a bump arena for
  short-lived trees), not in the generated C.

## Addendum: the linkage effect is not a pure win, and why it is still the right default

A large translation unit changes the picture. With `fib` plus 300 unrelated
functions in the same file, a `static fib` sometimes gets **fully inlined** into
`main` (GCC clones the recursion until the base cases are constant, 11 ms), and
sometimes gets no treatment at all (397 ms, no `part.0` split). External linkage
in the same large unit was a stable 233 ms.

So the honest statement is not "external is always faster". It is:

- `static` gives GCC permission to be *either* very aggressive (full inline,
  which only pays off when the argument is known) *or* completely passive
  (no split), depending on inlining budgets the compiler does not promise to
  keep stable between versions or unit sizes.
- External linkage reliably gets the base-case split, which is the treatment
  that pays for a benchmark like this one, where the recursion depth is not
  known at compile time.

The default now matches the pure backend (external), so both backends get the
same, predictable treatment. A program that wants the aggressive form back can
still be hand-tuned with `AE_CC` and explicit `-finline-limit`, but the
toolchain should not make that choice silently.

The measurement that matters for a release build is the one from the body of
this report: `ae build --release bench/fib.ae` at 221 ms against 431 ms before,
with the pure backend unchanged in shape at 246 ms.
