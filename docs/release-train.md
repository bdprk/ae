# Release train

Status: `1.0.2` technology preview, tagged `v1.0.2` on 2026-12-02. The
`v1.0.0`–`v1.0.2` tags are previews; the final 1.0 compatibility promise is not
closed (see [known-issues](stabilization/known-issues.md)). `1.0.0` was cut from
the rc.2 line; `1.0.1`/`1.0.2` are behavior-preserving architecture passes. The
maintainer waived the six-week observation window before the `1.0.0` tag; that
decision is recorded here rather than hidden. ADR-0248 is the authority for the
intended 1.0 scope; the final 1.0 gates below remain the release criterion.

## Channels

| Channel | Source | Cadence | Promise |
|---|---|---|---|
| nightly | `main` | daily (`nightly.yml`) | none; `#[unstable]` surface may change |
| beta | release branch cut from `main` | every six weeks (`beta.yml`) | frozen user-visible surface, bug fixes only |
| stable | promoted from beta | every six weeks | the 1.0 compatibility promise |

- **nightly** is a health signal, not a release. It builds the compiler and runs
  the unit-test and binary smoke checks on both tier-1 hosts. A red nightly is a
  reason to stop the train, not a version to publish.
- **beta** starts from a commit already green on `main`. The branch is cut, the
  version is bumped to the beta identifier, and `beta.yml` builds the same
  Windows x86-64 and Linux x86-64 assets as `release.yml` and attaches them to a
  GitHub pre-release. No unstable features are allowed in a beta.
- **stable** is promoted from the tested beta commit, never rebuilt from a
  different tree. The stable tag points at the commit whose beta artifacts and
  observation evidence were checked.

## Six-week cadence

1. **Week 0 — cut.** Branch `release/<version>` from `main`; land only the
   version bump and release notes; run `beta.yml`; publish the beta pre-release.
2. **Weeks 1–6 — observe.** No language, std, `ae.toml`/`ae.lock` or CLI-contract
   changes. Weekly: run the downstream corpus and compare output bytes; diff
   the conformance registry (additions only); run the API diff gate. Bug fixes
   and documentation may land.
3. **Week 6 — decide.** If the window recorded zero breaking changes, promote
   the beta commit to stable. If any breaking fix was required, cut the next
   beta/RC and **restart the six-week clock**.

`1.0.0-rc.1` was the start of the 1.0 window. On 2026-12-02 the maintainer
waived the remaining observation period and promoted the tested `rc.2` line to
`v1.0.0`; the compatibility, release and CI gates are recorded below.

## 0.9.x rehearsal

ADR-0248 requires at least one complete 0.9.x pass through the train
(nightly → beta → stable) before `1.0.0-rc.1`. The rehearsal proves the
branch-cut, asset, manifest and promotion steps with a version that cannot be
mistaken for 1.0.

**Status on 2026-12-02: performed locally on Windows x86-64 and passed; no
tag, push or publication happened in the real repository.**
`scripts/release_rehearsal.py` cloned the tree at `94e102a4` into a temporary
directory, committed the `0.9.0` bump there, ran `release_check.py`, built the
compiler, ran the hello-world smoke, created the local annotated tag
`v0.9.0-rehearsal`, verified the `ae release manifest`/`ae release verify`
round trip, and rebuilt a project with the previous commit's compiler. The
exact run output:

```text
[PASS] preflight
       source HEAD: 94e102a40fdf481a503f7c18381e295b5e1bdc00
       source branch: agent/release-rehearsal
       source tree: dirty (uncommitted changes are not copied)
       cargo 1.99.1 (5f94df478 2026-08-27)
       C compiler: D:\DevTools\WinLibs\mingw64\bin\gcc.EXE
[PASS] copy repository
       temp clone: C:\Users\trevv\AppData\Local\Temp\ae-release-rehearsal-k879xxmn\repo
       HEAD: 94e102a40fdf481a503f7c18381e295b5e1bdc00
       no target/ or untracked caches copied
[PASS] rewrite version to 0.9.0
       Cargo.toml and Cargo.lock: 0.9.0
       CHANGELOG.md: ## [0.9.0] rehearsal section
       bump commit: 3b288006f358e9060451901d91fa62d8d3b87f62
[PASS] release_check.py
       release-check: ae 0.9.0
       [PASS] workspace version matches `ae version --json`
              0.9.0 (windows/x86_64)
       [PASS] CHANGELOG has an entry for the current version
              [0.9.0]
       [PASS] check_conformance.py
              conformance: 17 cases registered, 17 in the baseline, all present
       [PASS] spec_coverage.py
              conformance cross-reference errors: 0
       [PASS] api_diff.py --check
              api-diff: no removed or changed stable items
       [PASS] cargo check --workspace --locked
              ok
       
       6 passed, 0 failed
[PASS] build compiler
       binary: C:\Users\trevv\AppData\Local\Temp\ae-release-rehearsal-k879xxmn\repo\target\release\ae.exe
       version --json: {"name":"ae","version":"0.9.0","target_os":"windows","target_arch":"x86_64"}
[PASS] hello-world smoke
       ae new + ae build + run -> 'Hello, ae!'
[PASS] annotated tag (temp clone only)
       v0.9.0-rehearsal -> 3b288006f358e9060451901d91fa62d8d3b87f62 (tag)
       real repository tag list: empty
       not pushed
[PASS] release manifest + verify
       manifest: manifest written to C:\Users\trevv\AppData\Local\Temp\ae-release-rehearsal-k879xxmn\release-manifest.sha256
       verify: manifest verified: C:\Users\trevv\AppData\Local\Temp\ae-release-rehearsal-k879xxmn\release-manifest.sha256
       tampered file rejected (exit 1): ae: hash mismatch for VERSION: expected 03627dfd7695e0e68ca0cb329b30582a35c49384d98227536edca14080eea08b, observed 6da0ee7e3c44886152008ef85a3ba7e3053a510f436a917f33d03be891d5e0eb
[PASS] rollback smoke
       older ref: 94e102a40fdf481a503f7c18381e295b5e1bdc00
       candidate output: 'Hello, ae!'
       older-ref output: 'Hello, ae!'
       identical: yes

rehearsal: source 94e102a40fdf, version 0.9.0, tag v0.9.0-rehearsal, date 2026-12-02
  PASS  preflight
  PASS  copy repository
  PASS  rewrite version to 0.9.0
  PASS  release_check.py
  PASS  build compiler
  PASS  hello-world smoke
  PASS  annotated tag (temp clone only)
  PASS  release manifest + verify
  PASS  rollback smoke
REHEARSAL PASS (9 passed, 0 failed)
```

This is local rehearsal evidence, not a published 0.9.0 release. The rollback
step mirrors `scripts/rollback-smoke.sh`: it builds the previous commit's
compiler, rebuilds the same project with it, and requires identical output. The
run does not cover Linux x86-64, signing/key handling, the published
beta/stable channels or a clean-host install; those remain release gates. Do
not tag `1.0.0-rc.1` until the remaining gates are closed and this evidence is
linked from the candidate release notes.

## Signing and key story

1.0 release binaries are **unsigned**. The integrity story is the published
`ae release manifest` (SHA-256 per file, verified by `ae release verify`) plus
the GitHub release checksums; the clean-host build and rollback rehearsal are
the reproducibility evidence. There is no project signing key in the 1.0
release path, and no maintainer key ceremony is claimed. A signing key and
transparency log can be added in 1.x without changing an accepted program or
the artifact format.

## Release-candidate freeze

From the `v1.0.0-rc.1` tag until `v1.0.0`:

- Only bug fixes and documentation may land. No accepted-syntax change, no std
  item removal or signature change, no `ae.toml`/`ae.lock` format change, and
  no CLI command, exit-code or diagnostic-contract change.
- Conformance cases are append-only: a changed observable outcome needs a new
  case id, never an edited old one.
- `scripts/api_diff.py --check` must report zero removed or changed public std
  signatures against `docs/stabilization/std-api-1.0.txt`; `release_check.py`
  runs it on every candidate.
- `scripts/std_doc_check.py` must report every public item in the stable std
  modules documented; `release_check.py` runs it on every candidate.
- The downstream corpus (`scripts/downstream_corpus.py`) must stay
  output-byte identical to its recorded baseline (currently 19/19 runnable
  packages; the original six rc.1 packages are unchanged and 13 packages were
  added during the rc.2 cycle).
- Any necessary breaking fix invalidates the window: cut `rc.2`, reset the
  six-week clock, and record the reason in the release notes.

## Gates for tagging 1.0

All items were required until 2026-12-02, when the maintainer waived the
six-week observation window and promoted the tested `rc.2` line. The
compatibility, release and CI gates below are green.

- [x] One 0.9.x rehearsal recorded locally on Windows x86-64 on 2026-12-02
      (see above); no publication or real-repository tag was performed then.
- [x] Six-week observation: **waived by the maintainer on 2026-12-02**. The
      API diff, conformance registry and downstream corpus are green; no
      breaking change was recorded before the waiver.
- [x] `python scripts/release_check.py` passes 8/8 on the final `1.0.0` tree.
- [x] `cargo check --workspace --locked` passes on the final tree.
- [x] The full `Test` workflow is green on Windows x86-64 and Linux x86-64 for
      the candidate code (`be7ae794`); the final commits after it are release
      documentation only.
- [x] Release artifacts verified: clean-host install (`scripts/release-smoke.sh`,
      M8.2.01) on the Linux CI leg, `ae release manifest` + SHA-256 verification
      (M8.2.02) and rollback rehearsal (M8.2.03) in the local rehearsal; the
      signing/key story is the unsigned-artifact + SHA-256 policy above.
- [x] Documentation complete: the spec, tutorial, 0.x → 1.0 migration guide,
      compatibility promise and item-by-item stable std API docs are in the
      tree; `scripts/std_doc_check.py` enforces the doc comments.
- [x] `docs/releases/1.0.0.md` reflects the release, `CHANGELOG.md` has the
      entry, and `ae version --json` reports the same version.
- [x] Clean tree; tag `v1.0.0` from the observed commit; publish final notes.

## Current release state (2026-12-02)

The workspace reports `1.0.2`; `docs/releases/1.0.0.md`,
`docs/releases/1.0.1.md` and `docs/releases/1.0.2.md` are the release notes, the
`v1.0.0`, `v1.0.1` and `v1.0.2` tags have Windows x86-64 and Linux x86-64
compiler assets (<https://github.com/bdprk/ae/releases/tag/v1.0.2>), and
`v1.0.0-rc.1`/`v1.0.0-rc.2` remain pre-releases. The 0.9.x rehearsal passed
locally on Windows x86-64; the full Windows/Linux CI for the candidate code
(`be7ae794`) and the polished 1.0.x lines, clean-host smoke, manifest and
rollback evidence are green; the documentation set is complete and the stable
std API is gated by `scripts/std_doc_check.py`. The 1.0.1 cleanup removed the
dead `Option`/`Result` copies, `VecRecord`/`StringRecord`, the duplicate LCG and
the duplicate env validators; 1.0.2 extracted the borrowed-argument and large
codegen expression helpers. Every stable signature is unchanged. The six-week
observation window was waived by the maintainer on 2026-12-02; no final-1.0 gate
remains.

## Observation log

| Week | Date | Commit | Evidence | Result |
|---|---|---|---|---|
| 0 | 2026-12-02 | `0b564da3` (`v1.0.0-rc.1`) | rc.1 tag, Windows/Linux `Test`, clean-host smoke, downstream corpus 6/6, `release_check.py` 7/7 at the tag | start |
| 0+ | 2026-12-02 | `cfe2c366` | downstream corpus expanded to 20 packages (19 runnable, 1 library), 19/19 pass, `release_check.py` 8/8 | pass |
| 0+ | 2026-12-02 | `c725084e` (`v1.0.0-rc.2`) | cold-build std-import fix, rc.2 tag, downstream 19/19, `release_check.py` 8/8, Windows/Linux `Test` green (run 46801499053) | pass |
| 0+ | 2026-12-02 | `f79cea23` | manual `nightly.yml` dispatch (run 46803000100): downstream corpus 19/19 and the release observation gates green on Windows and Linux | pass |
| 0+ | 2026-12-02 | `fa209bf7` | non-breaking audit fixes: allocator alignment honored (SA-5), drive-relative `C:foo` rejected (SA-17), `Instant` elapsed clamped (SA-9); run snapshots, generated-C verify, interp parity 0 diverged, workspace tests green | pass |
| 0+ | 2026-12-02 | `ead668aa` | behavior-preserving architecture pass: runtime C data files, package/LSP/emit/CLI splits, real `AtomicI64`; full workspace tests, generated-C gate and narrow package/LSP/codegen tests green | pass |
| 0+ | 2026-12-02 | `b36c9ea2` | interpreter split into `interp/{mod,eval_expr,eval_stmt,place,path,json,builtins}`; `cargo test -p ae-compiler --lib` 63 passed, interpreter parity 296 agreed / 0 diverged | pass |
| final | 2026-12-02 | `v1.0.0` | maintainer waived the six-week window; `release_check.py` 8/8, full workspace/clippy/generated-C/interp parity green, Windows/Linux `Test` green for `be7ae794`; final notes in `docs/releases/1.0.0.md` | released |
| 1.0.1 | 2026-12-02 | `v1.0.1` | polished patch: frontend context/prelude/typed_tree + scalar expression decomposition + dead internal/unstable module removal; `release_check.py` 8/8, full workspace/clippy/generated-C/parity green | released |
| 1.0.2 | 2026-12-02 | `v1.0.2` | second polish: borrowed-argument helper + large codegen expression arms; `release_check.py` 8/8, full workspace/clippy/generated-C/parity green | released |
