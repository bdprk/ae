# Documentation Policy

This repository separates user-facing language documentation from development
process records. The distinction is intentional: users should be able to find
the language contract quickly, while contributors can still recover the full
engineering history when needed.

## Repository surface

These paths are part of the public documentation surface:

- `README.md`
- `CHANGELOG.md`
- `CONTRIBUTING.md`
- `SECURITY.md`
- `docs/current-language.md`
- `docs/resource-model.md`
- `docs/platform-matrix.md`
- `docs/design.md`
- `docs/decisions.md`
- `docs/conformance.md`
- `docs/adr/`
- `docs/architecture/`
- `spec/`

Keep these documents current, concise, and written for readers who want to
understand or use the language.

## Process records

Development-time records belong in the external process archive, not at the
repository root and not in the main `docs/` index:

- `process-archive/handovers/` — agent and session handover notes.
- `process-archive/history/` — superseded plans, workbooks, baselines, and progress logs.
- `process-archive/failure-log/` — failure experience, incident notes, and debugging
  lessons. These are private engineering records and may contain sensitive
  local paths or host details.
- See `docs/process-records.md` for the archive index and local target.

Process records are retained for auditability. Do not delete them merely
because they are old; move them into the appropriate archive directory.

## What belongs where

| Material | Location |
|---|---|
| Current language semantics | `docs/current-language.md` |
| Current resource and ownership rules | `docs/resource-model.md` |
| Accepted architectural decisions | `docs/adr/` |
| Grammar and implementation inventories | `docs/architecture/` |
| Current conformance contract | `docs/conformance.md` |
| Active implementation ledger | `docs/implementation-ledger.md` |
| Generated current checklist | `docs/checklist.md` |
| Old master plans and workbooks | `process-archive/history/` |
| Session handoffs | `process-archive/handovers/` |
| Failure logs | `process-archive/failure-log/` |
| Historical progress snapshots | `process-archive/history/` |

## Rules for agents

1. Do not add new handover notes to `docs/` root or `docs/coordination/`.
   Put them in the external handover archive.
2. Do not add new failure entries to a root-level `agent-failure-log/`.
   Use the external failure-log archive.
3. Do not treat archived material as current specification. If an archived
   note conflicts with `docs/` or `spec/`, the current specification wins.
4. When a process record is superseded, move it rather than deleting it.
5. Keep all new documentation and comments in English.

## Migration status

The initial migration moved legacy handoffs, old plans, the large progress
log, and failure logs into the archive layout described above. Existing ADRs
that refer to `docs/plan.md` remain historical links; the archived target is
`process-archive/history/plan.md`.
