# SERVER-STATUS — server relay (SERVER-COORDINATION)

- Date: 2026-11-28 → 29 (+08:00); relay session opened 17:24, resumed
  2026-11-29 02:10 with the P0 closure pass (s5).
- Host: `instabox-node3` (instabox-evaluate-2, 4 cores, shared with other
  sessions' benchmarks and fuzz campaigns — load averaged 8.5-12 through
  this run; at times 5 diff_fuzz workers from other sessions were live).
- Relay checkouts (fresh `git archive` extractions of `origin/main`, each
  with a private in-tree `target/`, sources force-touched before every
  build per the standing mtime lesson):
  - `/data/home/ae-relay/` — segment s1, commit `9907ce26`
  - `/data/home/ae-relay2/` — segment s2, commit `9bfc9f86`
- Fresh binary pinned per segment via
  `AE_FUZZ_BIN=/data/home/<dir>/target/debug/ae`.

## s5 — P0 A–D closures + slice 120–122 element views verified (2026-11-29)

`origin/main` advanced five times during this pass (`b5d17679` →
`f9364482` → `4d04a586` → `171ae4b7` → `2d956828` → `625e54b5`). Every
code-bearing coordinate was re-synced as a fresh `git archive` extraction
with sources force-touched; coordinates whose delta was tests, docs or an
example only (`171ae4b7`, `625e54b5`) were applied as hash-verified file
deltas on top of the fresh tree. The relay edited no code.

| Segment | Tree | Result |
|---|---|---|
| s5 | `/data/home/ae-relay8` = `2d956828` (final captured tip) | **695 passed / 0 failed / 3 ignored**, 49/49 binaries, exit 0 (`suite.log`, `--no-fail-fast`) |
| s5a | `/data/home/ae-relay7` = `4d04a586` + test delta `171ae4b7` | 695/0/3, 49/49, exit 0; `171ae4b7` gates green (run_snapshots with `field_str_element.ae`, pure floor 207) |
| s5b | `/data/home/ae-relay6` = `f9364482` (P0 fix commit `dc60e99b`) | 695/0/3, 49/49, exit 0 |

Post-coordinate tip `625e54b5` adds docs, `examples/word_frequency.ae` and
the fuzzer kind-33 generator only — `git diff 2d956828 625e54b5` shows
**no compiler or runtime file**. The new example runs (exit 0) and the
ignored examples gate (`--ignored`, every example through both backends)
passes: 1 passed / 0 failed, 70.4s.

Sanitizer leg at `2d956828` (`scripts/verify_generated_c.py --sanitize
--leak`): **51 PASS / 0 FAIL**, exit 0 (`sanitize8.log`), baseline
`leak blocks=0`, every case `leak blocks=0 bytes=0`; includes the new
`text_builder_forin.ae` case from `2d956828`.

### Vec-owned-struct corpus addition (`34a6f7b3`, test-only)

`tests/run/vec_owned_struct.ae` (`vec[Doc]` push + element field reads
with an owned string field) has no compiler/runtime delta behind it:
`git diff 2d956828 4df0ca67` shows tests/docs only. On relay8 the
targeted ASan+LSan+UBSan run is clean (emit/gcc/run exit 0, stdout
`2\na\nb\n2` matches, no sanitizer output), and the fixture was added as
a relay-local case in `scripts/verify_generated_c.py`: **52 PASS / 0
FAIL**, exit 0 (`/data/home/ae-relay8/sanitize8_vec3.log`), all cases
`leak blocks=0 bytes=0`. `run_snapshots` (35.7s) and the pure gate
(127.2s, floor 209) pass with the fixture present.

### A–D closure

- **A closed (heap overflow).** Legacy emitted C carries
  `ncap = v->cap == 0 ? 4 : v->cap * 2` (`rc_leg.c:286`). On
  `reader_cursor.ae` legacy C: ASan+LSan exit 0, stdout `2\n4\ndone`;
  plain glibc build exit 0 (s4's `corrupted size vs. prev_size` abort is
  gone); pure C ASan exit 0. Negative control — reverting only that
  growth line in the emitted C — reproduces the original
  `heap-buffer-overflow WRITE of size 8` in `ae_gvec_push` →
  `ae_read_file_bytes_into` (1-byte region), exit 1. Evidence:
  `/data/home/ae-relay8/repro8/`.
- **B closed (self-contained fixture).** On the clean tree (no `work/`,
  no leftover `.bin`): `run_snapshots` passes (25.1s),
  `pure_mir_c11_pipeline_matches_fixture_output` passes (105.8s, floor
  208), and a direct `ae run tests/run/reader_cursor.ae` prints
  `2\n4\ndone`, exit 0, leaves no file.
- **C closed (emit-mir panic).** `ae emit-mir tests/run/map_field_borrow.ae`
  exits 0; `emit_mir_runs_clean_on_the_run_suite` green in the suite.
- **D closed (check drift).** `invalid_prelude_usage_is_rejected`,
  `float_rejections_keep_conversions_explicit`,
  `unrouted_bodies_are_diagnostics` all pass (1/1 each).

### Slice 120/121/122 double-owner paths under ASan/LSan/UBSan

Ten fixtures emitted through `ae emit-c` and run with
`-fsanitize=address,undefined -fno-sanitize-recover=all` and
`ASAN_OPTIONS=detect_leaks=1`: `counter_merge` (loop over strvec),
`field_receiver_indexing` (`w.words[0]`), `field_str_element`
(`d.words[0]`, `171ae4b7`), `text_builder_forin` (for-in over a vector
field, `0f4e6856`), `vector_element_field_reads`, `strvec_slot_pass`,
`heap_vec_strings`, `text_builder`, `word_count`, `counter_std`.
Every one: emit/gcc/run exit 0, stdout matches the committed `.stdout`,
`asan=0 ubsan=0`, and no LSan summary (the trivial-program baseline is
also clean) — **no ASan/LSan/UBSan hits to report**.

## Suite results (Linux, rustc 1.99.0 + gcc 14)

| Segment | Commit | Result |
|---|---|---|
| s1 | `9907ce26` | 695-class workspace: **693 passed / 2 failed / 3 ignored** across all 49 test binaries (`--no-fail-fast`, log `suite2.log`); gates green incl. corpus gate, diagnostic parity, route coverage |
| s2 | `9bfc9f86` | **695 passed / 0 failed / 3 ignored**, all 49 binaries ok, exit 0 (log `/data/home/ae-relay2/suite.log`) |
| s3 | `a35c8de9` | **695 passed / 0 failed / 3 ignored**, all 49 binaries ok, exit 0 (log `/data/home/ae-relay3/suite.log`) |
| s4 | `d86d8869` | **689 passed / 6 failed / 3 ignored** (`--no-fail-fast`, `/data/home/ae-relay4/suite2.log`) — **regressions landed between a35c8de9 and d86d8869**, four root causes below; all four closed in s5 |
| s5 | `2d956828` | **695 passed / 0 failed / 3 ignored**, 49/49 binaries, exit 0 (log `/data/home/ae-relay8/suite.log`); A–D re-confirmed, sanitizer 51/51 |

### s4 findings — four root causes behind the six failures (2026-11-29)

All diagnoses below were reproduced on the relay host with the relay's own
builds; repro C files are preserved at `/data/home/ae-relay4/repro/`
(`rc.c` pure, `rc_leg.c` legacy). Relay did not edit any code.

**ROOT A — P0, legacy-runtime heap corruption.** `run_snapshots` fails on
`tests/run/reader_cursor.ae` (when its file exists) because the LEGACY
emitted C aborts under glibc (`corrupted size vs. prev_size`, exit
134/SIGABRT). ASan on the legacy build pinpoints it:

```
ERROR: AddressSanitizer: heap-buffer-overflow ... WRITE of size 8
    #1 ae_gvec_push /tmp/rc_leg.c:288
    #2 ae_read_file_bytes_into /tmp/rc_leg.c:408
0x502000000031 is located 0 bytes after 1-byte region [0x...030,0x...031)
allocated by ... realloc ... ae_gvec_push /tmp/rc_leg.c:284
```

Mechanism: `ae_read_file_bytes_into` (the P4.2 file-bytes helper) seeds
`ae_gvec out = { NULL, 0, 0, sizeof(int64_t), NULL }` — cap 0 — and
pushes immediately; in `ae_gvec_push` the degenerate growth computes
`ncap = v->cap * 2 = 0`, `ae_alloc_resize(data, 0)` is
`realloc(NULL, 0)` (glibc: a minimal chunk; ASan: a 1-byte region), and
the `memcpy` then writes 8 bytes into it. Every fixture-pushed vector
elsewhere pre-reserves capacity, so only the new file-bytes path hits
it. Suggested one-line fix for the main agent: `ncap = v->cap == 0 ? 4 :
v->cap * 2` (or `cap * 2 + 1`) in `ae_gvec_push`. Masked on Windows by
MinGW allocator slack (8 bytes fit the minimum chunk), fatal on glibc.
The PURE backend is clean at -O0/-O1/ASan on the same fixture.

**ROOT B — fixture not self-contained on a fresh checkout.** The same
`reader_cursor.ae` writes to relative `work/repro/rt4.txt` and ignores
the write result; `try_write_file` does not create parent directories.
`/work/` is gitignored, so the main agent's tree carries it (tests pass
locally) while any fresh checkout — this relay's, and CI's — gets
`e1 cannot open file` / `e2 cannot open file`. This alone breaks
`run_snapshots` and `pure_mir_c11_pipeline_matches_fixture_output`
(expected `2\n4\ndone`, actual the e1/e2 lines) in a clean tree. Fix:
have the fixture (or the write helper) create the directories.

**ROOT C — compiler panic (crash, not a diagnostic).**
`emit_mir_runs_clean_on_the_run_suite` fails:

```
emit-mir failed on /data/home/ae-relay4/tests/run/map_field_borrow.ae:
thread '<unnamed>' panicked at crates/ae-ty/src/interner.rs:37:26:
index out of bounds: the len is 0 but the index is 0
```

`map_field_borrow.ae` (9908152b) emitted fine at a35c8de9 (s3 suite
green); one of the P3.4 map-borrow slices
(`3cefa5ea`/`1e3fc9a2`/`9d68ed16`, a35c8de9..d86d8869) introduced the
out-of-bounds interner access on the emit-mir route.

**ROOT D — check-layer drift from the method/prelude widenings.**
`invalid_prelude_usage_is_rejected`: `print(to_string("x"))` is now
ACCEPTED by check (the test pins rejection; likely the `&string`-argument
admission from `6dc1212e` reached the prelude spelling).
`float_rejections_keep_conversions_explicit`: `to_string(true)` is still
rejected but with wording the test no longer pins (`to_string expects an
i64, f64, string or string view`). `unrouted_bodies_are_diagnostics`:
the pinned program now produces `a statement that only calls a function
must end with '?'` where the test expects ok or a "legacy body parser"
diagnostic — the bare method-call statement change (`132871d9`).

### The s1 failures were stale pins, already fixed by slice 101

The two s1 failures were in `tests/execution.rs` negative assertions that
still pinned `c_size_of[string]()` / `c_align_of[string]()` as
must-be-rejected, while `f70a8c63` (P4.1 slice 9) had deliberately
admitted string layout queries (ledger pins 24/8):

```
---- c_alignment_matches_the_native_c_compiler stdout ----
thread 'c_alignment_matches_the_native_c_compiler' panicked at tests/execution.rs:5377:9:
accepted: fn main() { print(c_align_of[string]()); }

---- scalar_size_queries_in_generic_and_concrete_contexts stdout ----
thread 'scalar_size_queries_in_generic_and_concrete_contexts' panicked at tests/execution.rs:5405:9:
accepted: fn main() { print(c_size_of[string]()); }
```

Server reproduction at s1: fresh binary `ae run` prints 24 for
`print(c_size_of[string]())`; the stale 04dff421 binary rejects
("'string' is not a struct; the layout queries name concrete structs").
Slice 101 (commit `875469da`, in s2) migrated the pins to positive
assertions (24/8) — the s2 suite above is the Linux proof they pass.
Last local full suite had run at 04dff421, which is why the mismatch
surfaced first here.

Context: the other session's suite on the stale 04dff421 tree
(`/data/home/ae-r2/campaign2.log`) shows exactly 1 failure
(`declaration::tests::reads_attributes_on_structs_and_foreign_definitions`)
— the attribute-order bug `bf4dac28` fixed. Stale-tree artifact only.

## Differential fuzz (full untruncated logs, failures grep-able)

| Segment | Mode | Seeds so far | Failures | Status |
|---|---|---|---|---|
| s1 (`9907ce26` binary) | pure-subset 20k target | **4752** | **0** | stopped early (see note) |
| s2 (`9bfc9f86` binary) | pure-subset 20k | 2,196 ok | 0 real / 2,474 zero-line (ENOSPC class) | restarted chain hits the same compile-death bursts; stale binary, no ADR-0242 value |
| s3 (`a35c8de9` binary) | pure-subset 20k → mixed 20k | **6,898 ok** | **0** | still running toward 20k (03:36 +08:00 poll); mixed leg queued; final summaries (seeds, failures, seeds/s, fifth-mode compared/skipped) to be appended on `FUZZ_CHAIN_DONE` |

### The s2 ENOSPC incident (why the s2 chain stopped)

At s2 seed ~1987 every subsequent compile died instantly. All 1593
FAILURE lines carry `(0 lines)` — a compile-stage death — and **zero**
have non-zero line counts, i.e. no run-stage divergence hides among
them. Root cause verified on the host, not a timeout theory:

```
tmpfs           3.9G  3.9G  8.0K 100% /tmp
ae: writing generated C: No space left on device (os error 28)
```

`/tmp` (3.9 G tmpfs) filled up — TemporaryDirectory trees leaked by the
SIGTERM-killed orphan campaigns (the relay's own kills among them)
stacked on the live campaigns' workdirs. Accounting per the triage
guidance: the clean metric is **2194 ok seeds / 0 real failures**
(s2 pure, `9bfc9f86`); the 1593 FAILURE lines are environmental
compile-stage deaths with the df + probe excerpt above as proof. The
relay chain was stopped (its remaining seeds would all die the same
way), leaked tmpdirs were deleted only after verifying zero live
process references (each dir's /proc scan showed only the diagnostic
shell), and /tmp recovered to 54% used with the binary probe passing
again (`PROBE_EXIT=0`).

Seed-numbering note: main's generator gained the kind-31 heap-string
and kind-32 map-view shapes after `9bfc9f86`, so s2's seed stream is
not comparable to main's. The s3 restart on `a35c8de9` restores
comparable numbering and picks up the fixture migrations (including
`6da1640a`, which fixes the heap_map expected literal below — verified
present in the s3 tree).

Observed (NOT relay's): r2 stale-tree campaign2 (04dff421), r3 campaign3
on current main, one `--duration 1` mixed fuzzer (exited on its own
~14:5xZ when its hour elapsed). Process coordination per the main
agent's explicit authorization (~15:0xZ): killed the duplicated orphan
fuzzers by exact PID after verifying each PID's cwd/cmdline —
`1688745`/`1688746`/`1697459` (ae-r3 relaunch duplicates, current-main
surface), `1688708` (campaign2's mixed leg, cwd `/data/home/ae-r2`,
stale 04dff421 binary — no ADR-0242 value), and `1808021` (the relay's
own orphaned s1 mixed leg that survived the s1 chain kill, at ~66
seeds). The s2 chain is now the only large campaign besides r2's
leftovers; freed cores go to the s2 totals. Killed segments' partial
seed counts are lost (diff_fuzz prints summaries only at completion).

## Sanitizer leg

`python3 scripts/verify_generated_c.py --sanitize --leak` (legacy 41
fixtures, gcc + libasan/lsan):

- s1: **41 PASS / 0 FAIL**, every fixture `leak blocks=0 bytes=0`
  (`/data/home/ae-relay/sanitize.log`).
- s2 rerun (the case list grew to 48 with the heap-shape additions):
  **47 PASS**, all with `leak blocks=0 bytes=0`, and **1 harness
  failure** (`/data/home/ae-relay2/sanitize.log`) — fixed on main, see
  below:
- s3 rerun on `a35c8de9` (case list now 49): **49 PASS / 0 FAIL**,
  exit 0, every fixture `leak blocks=0 bytes=0`
  (`/data/home/ae-relay3/sanitize.log`) — the fixed heap_map entry
  included.

  ```
  AssertionError: ('tests/run/heap_map.ae', 0, b'true\n10\n0\ndone\n', b'[leak] blocks=0 bytes=0\n')
  ```

  Reading the tuple: returncode 0, program stdout `true\n10\n0\ndone\n`
  (byte-identical to the committed `tests/run/heap_map.stdout` modulo
  CRLF), stderr is the leakcheck line with **blocks=0 bytes=0** — the
  program is correct and leak-free. The failure was a stale expected
  literal in the harness: `scripts/verify_generated_c.py` line 239 pinned
  `("tests/run/heap_map.ae", b"true\n0\ndone", True)` — the fixture's
  output changed when slice "map writes through the borrow"
  (`664a314e`) added the second `map_inc` (7+3 → 10), and the case list
  was not updated. **Fixed on main by `6da1640a`** (the s3 tree carries
  `b"true\n10\n0\ndone"` at line 239; verified on the host).

New fixtures' emitted pure C compiled individually with
`gcc -std=c11 -O0 -fsanitize=address,leak`,
`ASAN_OPTIONS=detect_leaks=1`:

| Fixture | Result |
|---|---|
| `box_string.ae` | exit 0, no leak report, stdout matches fixture |
| `ptr_string_view.ae` | exit 0, no leak report, stdout matches fixture |
| `closure_capture_strvec.ae` | exit 0, no leak report, stdout matches fixture |
| `rc_shared.ae` | LSan: 16 bytes in 2 allocations — the `ae_cell_new` count cells of handles still alive at main's end; payload slots freed correctly. Matches the documented process-lifetime count-cell exemption (slices 84/92). With `detect_leaks=0`: exit 0, stdout matches. |
| `generic_inference_composite.ae` | LSan: 9 bytes in 1 allocation — the `box_new(9)` slot (`ae_std_alloc` deliberately mallocs size+1, so 8→9) owned by the still-live local `n` at exit. Bisect proof: the enum/string match path alone is clean (exit 0, no leaks); adding explicit `box_free(n)` clears the leak (exit 0). Same process-lifetime class, not a backend bug. With `detect_leaks=0`: exit 0, stdout matches. |

stdout comparison note: committed `tests/run/*.stdout` files carry CRLF
line endings; emitted programs print LF. Byte-equal modulo line endings
for all five (checked with `diff` after stripping CR).

## Session lessons (relay-specific)

1. `pwsh` is absent and Windows PowerShell 5.1 mangles the Chinese repo
   path, so `scripts/agent-worktree.ps1` cannot run from Git Bash on this
   machine; the relay worktree was created with plain `git worktree add`.
2. `.cargo/config.toml` is untracked (`.git/info/exclude`), so a server
   tarball extraction has no `target-dir` override and lands on the
   default in-tree `target/` — private per checkout. This keeps relay
   trees clear of the shared `/data/home/_cache/ae/target` other sessions
   build into, and makes the fresh-directory + touch procedure trivially
   safe.
3. The ZCode sandbox imposed an ssh egress cooldown (~10:05Z→13:25Z).
   All server workloads run under `nohup`, so nothing was lost.

## Outstanding

- s3 chain final summaries (pure 20k then mixed 20k) — when
  `FUZZ_CHAIN_DONE` appears in `/data/home/ae-relay3/fuzz-chain.log`,
  collect with
  `ssh instabox-node3 'cat /data/home/ae-relay3/fuzz-chain.log; tail -40 /data/home/ae-relay3/fuzz-pure.log; tail -40 /data/home/ae-relay3/fuzz-mixed.log'`
  and append seeds / failures / seeds-per-second / fifth-mode
  compared-skipped here, then push `agent/server-relay`. A server-side
  watcher also writes the chain + both log tails to
  `/data/home/ae-relay3/final-summary.txt` when the chain finishes, so
  the evidence survives a relay session ending first.
- s2 fuzz chain totals (pure + mixed) and the s2 sanitizer rerun result —
  amend this file and push again as they land (stale binary: no ADR-0242
  value).
- Fuzz accumulation toward the ADR-0242 50k-per-mode target: combined
  evidence so far on Linux = s1 pure 4752 + r3 segments + s2 in flight.
  The remaining precondition after suites went green on both hosts.
