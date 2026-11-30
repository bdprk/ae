# Support windows (M8.2.04)

Every platform the toolchain claims to support has an owner, a support
window, and an update channel. A platform without an owner is "experimental"
and makes no compatibility promise; the CI matrix (`.github/workflows/test.yml`)
is the enforcement for the two tier-1 hosts.

| Platform | Tier | Owner | Support window | Update channel |
|---|---|---|---|---|
| Windows x86-64 (MinGW toolchain) | 1 — release-blocking | repository owner (`trevv`) | from the 0.1 release through the next **minor** release after the current one (i.e. each minor release keeps the previous minor supported for one cycle) | `main` (continuous) and tagged releases |
| Linux x86-64 (glibc, gcc) | 1 — release-blocking | repository owner (`trevv`) | same window as Windows; both legs run on every push | `main` (continuous) and tagged releases |
| macOS x86-64 / ARM64 | 2 — experimental | unowned (best effort) | none promised; CI does not run it | source only |
| Linux ARM64 | 2 — experimental | unowned (best effort) | none promised; CI does not run it | source only |
| WebAssembly (wasm32) | 3 — planned | unowned | not supported | — |

## Rules

- A tier-1 platform must stay green on every push; a red tier-1 leg blocks a
  release and is fixed or the platform is demoted in this file (Hard Rule 10:
  claims follow evidence).
- The support window is measured in minor releases, not wall-clock dates,
  because the project ships when the checklist gates pass, not on a calendar.
- Security fixes ship to every supported minor release; feature work ships on
  `main` only.
- Demoting a platform requires an entry in the ledger explaining why, and a
  note here with the date.
