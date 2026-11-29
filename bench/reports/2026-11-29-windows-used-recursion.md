# Generated functions, `__attribute__((used))` and recursion (2026-11-29)

- Status: verified on Windows x86-64 (single host); Linux not measured.
- Source: expand branch, AE_USED change (legacy C emitter).
- Raw results: [2026-11-29-windows-suite-before-used.json](2026-11-29-windows-suite-before-used.json),
  [2026-11-29-windows-suite-after-used.json](2026-11-29-windows-suite-after-used.json).
- Purpose: the legacy C backend gave every program function internal linkage
  (`static`), which keeps two compiled programs from colliding. On a recursive
  function called once, gcc 16.2 then inlines the entry into the caller and keeps
  a recursive copy whose register allocation is worse; `__attribute__((used))`
  keeps the standalone definition without changing linkage. Not measured: other
  gcc versions, Clang, Linux, binary-size budget across a large program.

## Environment

Windows 11 x86-64, Intel i7-11800H @ 2.30 GHz, 16 GB; gcc 16.2.0
(MinGW-W64 ucrt posix seh). ae builds its release compiler and compiles the
generated C with `-O2`. Measurements taken while the machine was otherwise
idle apart from the harness.

## A/B on identical generated C

`ae emit-c` output for each workload was compiled twice: once as emitted and
once with `AE_USED ` stripped from the function signatures (the pre-change
text). Both binaries were warmed once and timed five times each, interleaved,
wall clock of the whole process; every run's stdout matched the fixture.

| Workload | with `AE_USED` | without | delta |
| --- | ---: | ---: | ---: |
| fib(40) | **0.199 s** | 0.338 s | **-41%** |
| map | 0.1247 s | 0.1271 s | -1.9% |
| text | 0.0160 s | 0.0159 s | +0.6% |
| textlazy | 0.0117 s | 0.0122 s | -4.1% |
| sum | 0.0055 s | 0.0052 s | +5.8% (0.3 ms) |

## Shared runner, all five workloads (ae column, median of five)

| Workload | before | after | delta |
| --- | ---: | ---: | ---: |
| sum | 28 ms | 28 ms | +1% |
| fib | 369 ms | **221 ms** | **-40%** |
| text | 39 ms | 40 ms | +3% |
| textlazy | 36 ms | 38 ms | +6% (within run-to-run noise; the isolated A/B says -4%) |
| map | 150 ms | 145 ms | -3% |

Non-ae columns moved by up to 16% between the two runs without any change to
their sources, which bounds the run-to-run noise of this suite at roughly that
size.

## Reading

- The win is entirely the recursive body's codegen. With `static` and one call
  site, gcc keeps a body that spills across each recursive call
  (`push`/spill/`call`/`reload`); with the symbol forced to exist, it applies
  partial inlining and allocates callee-saved registers instead. Recompiling the
  same C with `-fno-partial-inlining` reproduces the slow number (0.336 s), and
  removing `static` (external linkage) reproduces the fast one — so the effect
  is the inliner's decision, not the attribute itself.
- Nothing else regresses: the non-recursive workloads are flat within noise, and
  the attribute only forces functions that gcc would otherwise delete as unused
  to stay in the binary (two unused one-line functions add 72 bytes to the
  executable).
- Limitation: the attribute is GCC/Clang-specific; the macro expands to nothing
  elsewhere, so other C compilers keep the previous codegen.
