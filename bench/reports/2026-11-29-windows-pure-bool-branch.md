# The pure backend's two-way bool switch is a branch (2026-11-29)

- Status: verified on Windows x86-64; Linux not measured.
- Source: expand branch, pure C emitter (SwitchInt on a bool).
- Raw results: [2026-11-29-windows-pure-bool-branch.json](2026-11-29-windows-pure-bool-branch.json).
- Purpose: the pure MIR backend emitted every `SwitchInt` as a C `switch`, including the
  two-way branch on a `bool`. On the recursion benchmark that spelling costs 18%, because
  gcc turns a two-case switch into an indirect jump. Not measured: other discriminant
  widths, other compilers.

## Environment

Windows 11 x86-64, Intel i7-11800H @ 2.30 GHz, 16 GB; gcc 16.2.0 (MinGW-W64 ucrt posix
seh), rustc 1.99.1. `bench/fib.ae` (naive recursion, depth from argv, 331M calls), every
timed run validated against `102334155`.

## A/B on identical generated C

The pure C for `fib` was compiled twice: as emitted (`switch ((uint64_t)(_2)) { case 0: …;
default: …; }`) and with that switch rewritten as `if (!(_2)) goto bb2; else goto bb1;`.
Ten interleaved rounds each:

| Spelling | median | min |
| --- | ---: | ---: |
| two-case `switch` | 0.265 s | 0.262 s |
| `if` / `else` | **0.218 s** | 0.212 s |

## After the emitter change

`SwitchInt` now emits `if`/`else` when the discriminant local is a `bool` and the cases
are a subset of {0, 1}; every other switch keeps the table (and a bool switch with neither
case falls back to the table). Built binaries, 8 interleaved rounds:

| Binary | median | min |
| --- | ---: | ---: |
| ae legacy (`switch` program shape unchanged) | **0.204 s** | 0.201 s |
| ae pure, after | 0.221 s | 0.216 s |
| Rust `-C overflow-checks=on` | 0.347 s | 0.344 s |

The pure backend moves from 0.258 s (its measurement before this change, same host) to
0.221 s, and both ae backends now run this workload ~40% faster than Rust with the same
overflow checks.

## Reading

- The win is the branch shape, not the surrounding code: on the same generated C the two
  spellings differ by 18%, and the emitter change reproduces it.
- Correctness is covered by the pure corpus gate (244 fixtures emit, compile and match the
  legacy backend's stdout byte-for-byte), which is what makes a control-flow rewrite safe
  to land.
- Limitation: one workload, one host, gcc only.
