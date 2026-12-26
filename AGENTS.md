# Agent entrypoint

Mechanical rules are executable in this repository. This file is the command
index plus the few coordination rules CI cannot see; it is not a second
specification. When a rule can run, it runs in `.github/workflows/test.yml`.

## Pushing to GitHub

- Push the current branch to `origin` as soon as each coherent commit
  lands. Do not let unpushed commits accumulate locally.
- Keep the gap between pushes short: push after every commit slice and
  never leave more than roughly 30 minutes, or one unfinished slice, of
  work unpushed.
- Split large changes into several commits and push incrementally instead
  of batching the whole change to the end.
- Pushing a branch is expected for agent and feature branches; a push does
  not merge the branch.
- The contribution graph and repository activity count default-branch
  commits only, so a branch push keeps work safe but stays invisible there.
  Merge finished slices into `main` and push `main` at least once a day;
  never let `main` sit more than a day behind the work on feature branches.

These rules exist because several agents share one machine and one
repository. Ignoring them produces interleaved edits, uncommitted work and
commits attributed to the wrong account.

## Start every session

```
python scripts/agent_brief.py
```

It prints branch/HEAD/dirty files, every worktree, active claims, open P0/P1
entries, recent commits, and the gate commands. Use that output instead of
rereading status documents that drift.

## Gates (already in CI)

| Rule | Command |
|---|---|
| crate DAG, file budgets, `thread_local!`/`static mut` | `python scripts/arch_lint.py --check` |
| standard-library layering + module registry freeze gate | `python scripts/std_layering.py` |
| Markdown links and renamed/archived docs | `python scripts/docs_lint.py --check` |
| commit subject `<type>(<scope>): <summary>` | `python scripts/check_commits.py --range origin/main..HEAD` |
| CLI behavior (new/run/test/build/fmt/check/cache) | `python scripts/verify_cli_features.py --ae <binary>` |
| conformance append-only, spec coverage, std API/docs | `check_conformance.py`, `spec_coverage.py`, `api_diff.py`, `std_doc_check.py` |
| Agent lab course and package template | `python scripts/agent_lab_check.py --ae <ae binary>` |
| AE-written checker pipeline (parser → MIR) | `python scripts/selfhost_check_parity.py --backend pure` |
| tests, clippy, backend parity, sanitizers, release smoke | the `Test` workflow |

Install the commit hook once per clone:

```
python scripts/check_commits.py --install-hook
```

Allowed types and the exact subject grammar live in `scripts/check_commits.py`.

## Isolation (coordination; CI cannot inspect your machine)

- Never edit the primary checkout while another agent has uncommitted changes
  there.
- One agent = one worktree + one branch:

  ```
  powershell -File scripts/agent-worktree.ps1 -Action new -Name <agent> -Base main
  ```

  (`pwsh -File` on hosts with PowerShell 7.) This creates branch
  `agent/<agent>` and a worktree under `<area>/worktrees/<agent>`.
- Claim an area before editing shared code, release it after the slice:

  ```
  powershell -File scripts/agent-worktree.ps1 -Action claim -Name <agent> -Area <area>
  powershell -File scripts/agent-worktree.ps1 -Action release -Name <agent> -Area <area>
  ```

  Valid areas are defined and validated in `scripts/agent-worktree.ps1`;
  `-Action status` prints them. A second claim on the same area within 12 hours
  is a conflict; coordinate instead of editing anyway.
- Remove your worktree after the branch is merged:
  `... -Action remove -Name <agent>`.

## Commits

- One coherent slice per commit; stage explicit paths, never `git add -A` in a
  worktree that may contain another agent's files.
- Keep the change compiling before merge. Run the narrowest relevant gate while
  editing; the full matrix belongs to CI and the release train.
- Uncommitted work is snapshotted to local `refs/wip/<timestamp>` every 10
  minutes (`git wip` forces one); snapshots are never pushed.

## Test hosts

- Prefer the InstaBox `eva` box for builds and tests (4 vCPU / 8 GiB, Debian 12)
  per `D:\用户\trevv\桌面\矩阵\2-InstaBox\AGENTS.md`. Local Windows runs are
  fallback only and must be labelled as such.

## Handover

- Your final message must state: branch, worktree path, commits, what works,
  what is half-done, the next command to run, and blockers.
- Do not commit handover files to `docs/`; process records belong to the
  external archive.
- Never leave `main` dirty. If you must stop mid-change, snapshot it (`git wip`)
  and say so.