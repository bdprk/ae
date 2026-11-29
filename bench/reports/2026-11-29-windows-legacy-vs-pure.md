# Legacy C backend vs pure-MIR C backend — 2026-11-29 re-measurement

- Status: exploratory; one Windows host (i7-11800H, gcc 16.2.0), release builds only.
- Source: expand branch after the overflow-builtin, `used`-attribute and bool-branch changes.
- Raw results: [legacy](2026-11-29-windows-suite-legacy.json),
  [pure](2026-11-29-windows-suite-pure.json).
- Purpose: the 2026-11-27 comparison predates the three codegen changes; this re-measures
  both backends on the five shared-runner workloads with `python bench/run.py --release`
  (legacy column) and `python bench/run.py --release --pure` (pure column). Not measured:
  development builds, cold builds, other hosts.

## Results (ae column, median of five runs, ms)

| Workload | legacy | pure | pure vs legacy |
| --- | ---: | ---: | ---: |
| sum | **31** | 35 | +13% |
| fib | **228** | 251 | +10% |
| text | **46** | 65 | +41% |
| textlazy | **41** | 42 | +2% |
| map | **151** | 174 | +15% |

Go/Rust/Python columns and the full JSON are in the linked files; the two runs were taken
about an hour apart on an otherwise idle machine, so cross-run noise applies to the
absolute numbers.

## Reading

- The `used` attribute (ADR-0246) closed the legacy backend's recursion gap and then some:
  legacy fib went 369 → 228 ms across the day while the pure backend, which never had the
  single-caller inlining problem, stayed near 250 ms. The legacy backend is now the faster
  one on every workload measured.
- The largest gap is `text` (46 vs 65 ms, +41%). Both backends compile the same source and
  the same gcc flags, so the difference is in the emitted string handling and the runtime
  family it calls; this is the first thing to profile if the pure backend is to become the
  default. `textlazy` (which never materialises tokens) is a tie, so the cost is in token
  materialisation.
- `map` (+15%) and `sum` (+13%) are smaller but consistent with the same direction: the
  pure backend's expression-level emission no longer pays for itself after the legacy
  backend's helpers improved.
- This is a single-host, exploratory comparison; it does not change any decision by
  itself, but it is the evidence a decision to switch the default backend would need to
  answer.
