# Process Records

Development process records are kept outside the public documentation tree.
They are retained for auditability, but they are not part of the current
language contract and must not be treated as current specifications.

The logical archive root is `process-archive/`. On this machine it maps to the
following local directory:

`D:/用户/trevv/桌面/projects-bdprk-副号/新建文件夹/`

## Archive layout

| Path | Contents |
|---|---|
| `process-archive/handovers/` | Historical handover and coordination notes. |
| `process-archive/history/` | Superseded plans, workbooks, baselines, and the large progress log. |
| `process-archive/failure-log/agent-failure-log/` | Failure experience and debugging lessons. |

## Rules

- Do not link archived notes from the user-facing documentation index.
- Do not use archived plans or handovers as evidence for current behavior.
- Use `docs/current-language.md`, `docs/resource-model.md`, `docs/adr/`, and
  `spec/` as the current source of truth.
- When a new process record is created, place it in the archive, not at the
  repository root or under `docs/`.
- Keep archived records in English where practical; pre-existing Chinese
  records are retained unchanged.
