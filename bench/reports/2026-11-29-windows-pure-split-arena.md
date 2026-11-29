# Arena-backed split in the pure C backend (2026-11-29)

- Status: verified on Windows x86-64; Linux ASan run linked below.
- Source: expand branch, `crates/ae-codegen-c/src/runtime.rs` only.
- Purpose: the pure-MIR C backend was 41% slower than legacy on the `text`
  workload (65 ms vs 46 ms in `bench/reports/2026-11-29-windows-legacy-vs-pure.md`).
  A parallel investigation (4 agents: runtime source diff, generated-C
  disassembly, staged wall-clock measurement, emitter feasibility) localised
  ~97% of the gap to `split()` / token-vector ownership, and a fifth agent
  reconciled the findings. This slice implements its recommended fix.

## Root cause (evidence from the investigation)

`bench/text.ae` splits a 2.6 MB file into ~400,001 tokens. Legacy `ae_split`
(`crates/ae-compiler/src/runtime.c`, ADR-49) is two-pass: it counts tokens and
bytes, then allocates **two** blocks (the element array and one shared byte
arena) and makes every token a borrowed view into the arena. Pure
`ae_vec_split` instead called `ae_str_alloc_copy` once per token — ~400k
mallocs, ~400k memcpy's, ~1.6M atomic budget operations — and
`ae_vec_release` freed each token through a non-inlinable drop function
pointer (~400k indirect calls + frees). The per-token summation loop was
measured at <1 ms in both backends and ruled out; `emit.rs` was explicitly
left untouched.

## Change

`ae_vec` gains an `arena` field (NULL for every ordinary vector), released
together with `data` and transferred by `ae_vec_take`. `ae_vec_split` and
`ae_vec_lines` now use the legacy two-pass shape: exact-size element array +
one byte arena, borrowed `ae_str` elements (`owned = false`), and a NULL drop
thunk. Each token keeps its NUL terminator. The arena is a separate
allocation from `data`, so a later `push`/`realloc` cannot invalidate the
borrowed views. Every other `ae_vec_new(sizeof(ae_str), ae_str_release_elem)`
caller (args, keys, other genuinely independent strings) keeps its owned
path, so this is not a global ownership change.

Supporting test update: `emit_pure_c_owns_and_releases_vectors` pins the
`ae_vec` layout in the emitted C text, so the new field is reflected there.

## Results (release, `python bench/run.py --release [--pure] --workload ...`)

| Workload | legacy | pure | before this slice (pure) |
| --- | ---: | ---: | ---: |
| text | 49.8 ms | **48.9 ms** | 65 ms |
| textlazy (control, no materialisation) | 40.6 ms | 40.5 ms | 42 ms |

Median of five runs; `run_ms` samples have a cold-first-run tail
(`[88, 71, 45, 50, 45]` and `[83, 44, 48, 49, 73]`), so the medians, not the
first sample, are the comparison. A separate direct-binary timing without the
runner's build passes gave legacy 22.1 ms / pure 23.7 ms (ratio 1.08),
consistent with the runner: the ~19 ms gap is gone, pure is now within ~0–8%
of legacy.

## Verification

- `cargo test --test pure_e2e_corpus_gate`: 245/245 fixtures emit, compile and
  match legacy stdout byte-for-byte (covers split, lines, join, concat,
  indexing and vector ownership).
- `cargo test --test execution`: 381/381.
- `python scripts/verify_generated_c.py --leak`: all cases at the trivial
  allocation baseline — the two arena blocks are freed exactly once.
- `python scripts/interp_parity.py --max 0`: agreed=243, uncovered=54,
  diverged=0.
- `scripts/wsl-linux-gate.sh` (`verify_generated_c.py --sanitize`): Linux
  AddressSanitizer run (borrowed views, no use-after-free).
- `python scripts/diff_fuzz.py --seeds 300 --start 6000`: differential seeds
  across all five modes.
- `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace --locked`.

## Limitations

One host, gcc 16.2, release only. The remaining small residual (a few ms on
some samples) is the 24-byte `ae_str` element stride versus the legacy
16-byte `ae_string`; changing that representation is a global ownership
change with high risk and was deliberately not attempted. An arena-backed
vector whose caller later pushes an independently owned string keeps the
NULL drop, so that new element is not individually freed — the corpus and
leak gate do not exercise that shape today.
