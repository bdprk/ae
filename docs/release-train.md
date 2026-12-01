# Release train

Status: release machinery and the `1.0.0-rc.1` candidate checklist. The six-week
1.0 observation window has **not** run; nothing in this document claims that 1.0
has passed it. ADR-0248 is the authority for 1.0 scope and the compatibility
promise; §6 of the 1.0 roadmap is the schedule this document implements.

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

`1.0.0-rc.1` is the start of the 1.0 window, not a shortcut past it: the full
six weeks must elapse before `v1.0.0` may be tagged.

## 0.9.x rehearsal

ADR-0248 requires at least one complete 0.9.x pass through the train
(nightly → beta → stable) before `1.0.0-rc.1`. The rehearsal proves the
branch-cut, asset, manifest and promotion steps with a version that cannot be
mistaken for 1.0. **Status on 2026-12-02: not yet performed in this tree.**
Do not tag `1.0.0-rc.1` until a 0.9.x rehearsal has completed and its evidence
is linked from the candidate release notes.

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
- The downstream corpus must be output-byte identical to the rc.1 baseline.
- Any necessary breaking fix invalidates the window: cut `rc.2`, reset the
  six-week clock, and record the reason in the release notes.

## Gates for tagging 1.0

All items are required. The 0.9.x rehearsal and the six-week observation are
not yet satisfied; `scripts/release_check.py` covers the mechanical checks that
can run today.

- [ ] One complete 0.9.x rehearsal recorded (see above).
- [ ] One full six-week cycle since `1.0.0-rc.1` with zero breaking changes,
      evidenced by `scripts/api_diff.py`, an append-only conformance diff and a
      byte-identical downstream corpus.
- [ ] `python scripts/release_check.py` passes on the exact tag commit.
- [ ] `cargo check --workspace --locked` passes on the exact tag commit.
- [ ] The full `Test` workflow is green on Windows x86-64 and Linux x86-64.
- [ ] Release artifacts verified: clean-host install (`scripts/release-smoke.sh`,
      M8.2.01), `ae release manifest` + SHA-256 verification (M8.2.02), rollback
      rehearsal (M8.2.03), and a decided signing/key story.
- [ ] Documentation complete: spec draft, `ae doc` std API docs, tutorial,
      0.x → 1.0 migration guide, and the published compatibility-promise
      document.
- [ ] `docs/releases/1.0.0-rc.1.md` reflects the final candidate, `CHANGELOG.md`
      has the entry, and `ae version --json` reports the same version.
- [ ] Clean tree; tag `v1.0.0` from the observed commit; publish release notes.

## Current candidate state (2026-12-02)

The workspace reports `1.0.0-rc.1` and `docs/releases/1.0.0-rc.1.md` is checked
in as **unreleased candidate notes**. The `v1.0.0-rc.1` tag does not exist. The
0.9.x rehearsal, the six-week observation window and the remaining
documentation/signing gates are open; the API-diff tool and its baseline are in
the tree and green. A 1.0 tag would be premature.
