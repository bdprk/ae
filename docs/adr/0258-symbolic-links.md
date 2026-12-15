# ADR-0258: Symbolic link resolution and creation

- Status: Implemented (Dual platform; Windows creation needs the symlink privilege)
- Date: 2026-12-14
- Associated Milestone: S1.B #8 (filesystem surface)

## Context

The filesystem surface could read, write, copy, rename and remove paths but
had no notion of symbolic links: a program could not inspect what a link points
at, could not ask for the canonical path a chain of links resolves to, and
could not create a link. Tooling that walks a source tree (a package index, a
build system) needs all three.

## Decision

Three result-returning builtins, following the existing `try_*` family:

- `try_read_link(path) -> ReadResult` — the target stored in the link.
- `try_real_path(path) -> ReadResult` — the canonical absolute path.
- `try_symlink(target, link) -> StatusResult` — create a symbolic link.

`std/std/fs_link.ae` re-exports them as `read_link`, `real_path` and
`make_symlink`.

POSIX uses `readlink`, `realpath` (the allocator-returning form) and `symlink`
on a NUL-terminated copy of the path. Windows:

- `read_link` opens the link with `FILE_FLAG_OPEN_REPARSE_POINT` and reads the
  reparse point with `DeviceIoControl(FSCTL_GET_REPARSE_POINT)`; the
  substitute/print name offsets in the symlink and mount-point layouts select
  the stored target, converted from UTF-16.
- `real_path` opens the path with `FILE_FLAG_BACKUP_SEMANTICS` and asks
  `GetFinalPathNameByHandleW` for the normalized path; the `\\?\` prefix the
  API adds is stripped.
- `symlink` calls `CreateSymbolicLinkW` with
  `SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE`, retries without the flag for
  systems that reject it, and reports the privilege error (`1314`) as
  "symlink privilege not held".

Both blocks live next to the other filesystem helpers in the pure runtime and
declare only the Win32 entry points they use, matching the runtime's
declaration-only convention.

## Evidence

- `tests/run/fs_link.ae` (+ `.stdout`): creates a target file, links it, reads
  the stored target (`ae_link_target.txt`), resolves a non-empty canonical
  path, and confirms a missing link reports an error. Output:
  `made / ae_link_target.txt / true / true`.
- A standalone C harness of the same block prints the same four lines on
  Linux (gcc `-std=c11 -Wall -Werror`), and compiles and links on
  Windows/MinGW; on a machine without Developer Mode, link creation reports
  the privilege error instead of a bogus success.
- The interpreter implements the three expressions with `std::fs::read_link`,
  `std::fs::canonicalize` and `std::os::unix::fs::symlink` /
  `std::os::windows::fs::symlink_file` (with a directory fallback).

## Consequences

- A link's stored target can be relative; `real_path` is the operation that
  yields an absolute resolved path.
- Windows link creation is subject to the system's developer-mode or
  administrator privilege; the failure is reported, never treated as success.
- `read_link` on a path that is not a link reports an error rather than an
  empty target.
- Revisit criteria: a handle-based path type could add `read_link` on an open
  descriptor and avoid the second lookup.