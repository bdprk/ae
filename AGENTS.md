# Working rules for every agent in this repository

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

## Before you touch anything

1. `git status -sb`, `git rev-parse --short HEAD`, `git worktree list`.
2. Read `docs/code-style.md`, `docs/current-language.md` and
   `docs/resource-model.md`.
3. Read `spec/README.md` and `docs/stabilization/breaking-changes.md`.
4. Read `docs/adr/README.md` for the active decision set.
5. Process records and handovers live in the external archive; archived
   material is not current specification.

## Isolation (mandatory)

- Never edit the primary checkout while another agent has uncommitted
  changes there.
- One agent = one worktree + one branch:

  ```
  pwsh scripts/agent-worktree.ps1 -Action new -Name <agent> -Base main
  ```

  This creates branch `agent/<agent>` and a worktree under
  `<area>/worktrees/<agent>`.
- The primary checkout stays on `main` and clean; only tested merges land
  there.
- Remove your worktree when the branch is merged:
  `pwsh scripts/agent-worktree.ps1 -Action remove -Name <agent>`.

## Claim the area you are editing

- Before editing shared code:

  ```
  pwsh scripts/agent-worktree.ps1 -Action claim -Name <agent> -Area <area>
  ```

- Areas: `parser`, `borrow`, `resolver`, `typecheck`, `mir`, `codegen`,
  `runtime`, `stdlib`, `docs`, `scripts`, `packaging`.
- A second claim on the same area within 12 hours is reported as a
  conflict; coordinate instead of editing anyway.
- Release when your slice is committed:
  `pwsh scripts/agent-worktree.ps1 -Action release -Name <agent> -Area <area>`.

## Commits

- One coherent slice per commit, message `type: summary` (`feat:` `fix:`
  `docs:` `refactor:` `test:` `chore:`).
- Stage explicit paths. Never `git add -A` a worktree that may contain
  another agent's files.
- Run the narrowest relevant check while editing. Full release gates
  (`cargo test --workspace --locked`, `verify_generated_c.py`,
  `interp_parity.py`) belong to the release train, not every edit.
- Keep the change compiling before merge; do not accumulate stability-test
  ceremony in feature or refactor commits.
- Uncommitted work is snapshotted every 10 minutes into local
  `refs/wip/<timestamp>`; `git wip` forces a snapshot, `git wip-list`
  lists them. Snapshots are local-only and never pushed.

## Testing servers

- Prefer the InstaBox `eva` box for builds and tests (4 vCPU / 8 GiB, Debian 12,
  rustc 1.99, gcc 14.2). `instabox resume eva`; sync and run commands per
  `D:\用户\trevv\桌面\矩阵\2-InstaBox\AGENTS.md`.
- Local Windows runs are fallback only and must be labelled as such.
- GCP and Vultr are currently unreachable (status in the same file).

## Handover

- Write handover notes to the external handover archive.
  Do not add new handover files to `docs/` or commit them to the repository
  unless the user explicitly asks.
- Your final message must state: branch, worktree path, commits, what
  works, what is half-done, the next command to run, and blockers.
- Never leave `main` dirty. If you must stop mid-change, snapshot it
  (`git wip`) and say so in the handover.
