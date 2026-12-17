# ADR-0271: Durable replacement, repository matching and JSONL logging

- Status: Implemented (`std/std/fs_atomic.ae`, `gitignore.ae`, `log_file.ae`)
- Date: 2026-12-17
- Associated Milestone: Pi-class persistence and workspace tools

## Context

Session files, logs and configuration are often written by more than one
window or worker. A lock around a replacement is useful only if the
replacement is atomic and a failed rename leaves the old file intact. The
previous fallback could delete the destination when rename failed, turning an
error into data loss. Concurrent writers could also reserve the same temporary
directory because recursive `mkdir` treats an existing directory as success.

Structured logs need to remain one valid record per line under concurrent
writers and rotation. Repository scanning needs the `.gitignore` semantics
that change whether a path is a file or directory, especially parent-directory
exclusion, negation, anchoring and `**`.

## Decision

### Atomic replacement

`write_atomic(path, text)` derives a cross-process lock key from the canonical
parent directory and target name, then acquires a file lock in the environment
temporary directory, `/tmp` or the target parent as a last fallback. It
reserves a unique temporary directory, writes through the durable file path and
renames the completed value over the destination.

Any failure removes only the newly created temporary file and directory. The
runtime rename replaces the old target without first deleting it; the write
and rename paths sync the file and, on POSIX, best-effort sync the parent
directory.

### `.gitignore`

`std/std/gitignore.ae` parses comments, escaped leading markers, escaped
wildcards, negated rules and trailing-space rules. Matching distinguishes
files from directories, normalizes Windows separators, handles anchored rules,
whole-segment `**`, directory rules and the rule that a child cannot be
re-included after an excluded parent. The repository walker applies the
matched directory rule before descending and filters entries by their actual
filesystem kind.

### Structured logging

`std/std/log_file.ae` writes one JSON object plus newline. The record contains
`ts_ms`, `level`, `target`, `message` and a validated `fields` object. String
values use the JSON writer, so quotes, tabs, newlines and control characters
cannot split one event into multiple physical lines.

Rotating writes hold one exclusive sidecar lock across the size check,
renaming of backup generations and append. A record larger than the configured
cap is rejected rather than silently producing an oversized file. The JSONL
entry point returns a `LogWriteResult` that distinguishes filtering, invalid
fields, oversized input, lock failure, rotation failure and append failure.

`std/std/agent_events.ae` uses the same escaping and timestamp fields for
session event traces.

## Evidence

- `tests/run/fs_atomic.ae` verifies replacement and failure behavior.
- `tests/run/fs_atomic_concurrent.ae` runs four writers against one target and
  verifies every completed replacement remains a complete value.
- `tests/run/gitignore.ae` covers negation, escaped markers, parent exclusion,
  directory matching, anchored patterns, `**` and Windows-style paths.
- `tests/run/log_file.ae` verifies JSONL escaping, field validation, size
  rejection, rotation and concurrent sidecar locking.

## Consequences

- Concurrent session writers serialize only the small replacement critical
  section; readers see either the old complete file or the new complete file.
- Log records can be parsed independently even when message and field text
  contains line breaks.
- Workspace scans agree with ignore decisions before descending large trees.

## Boundaries

- Locks are advisory; a writer that bypasses `write_atomic` or the log lock can
  still race with them.
- Atomic rename is guaranteed within one filesystem. Moving across devices
  fails and preserves the old target.
- JSONL fields must be a JSON object. Nested application schemas are not
  enforced by the logging layer.
- Rotation is size-triggered and caller-driven; there is no background
  retention scheduler or time-based policy.
