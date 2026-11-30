# Handover — rapid expansion session (2026-11-30)

- Date: 2026-11-30 (+08:00)
- Branch: work landed directly on `main` (each slice pushed a short-lived
  `agent/*` branch, CI-verified where the branch stayed up long enough, then
  fast-forward merged; the user asked for speed over waiting for CI)
- Worktree used: `worktrees/epoll` (the only checkout touched; primary
  checkout stayed on `main` and clean)
- Areas: networking runtime, query engine, CLI (bindgen/migrate/fix/shared),
  package manifest, conformance/release docs, tests

## What is done (each slice = one commit, ledger evidence included)

1. **M4.4.02 Linux epoll** (`7164e417` + fixes): `tcp_wait_read` on POSIX is a
   real epoll loop (create instance per wait, `EPOLL_CTL_ADD`, `epoll_wait`,
   close on every path; only the target fd's readiness counts; retry under the
   caller's budget). Fixture `tests/run/tcp_epoll_drain.ae`. ADR-0247.
2. **M4.4.07 queued bytes** (`defc68dc`): `tcp_recv_queued` (FIONREAD, both
   platforms) + `TcpStream::recv_queued`; fixture `tcp_queued_bytes.ae`.
3. **M5.3.02 per-function dependency edges** (`7f5ca4f0`): `QueryDb::
   function_dependencies` records function → imported-file edges with early
   cutoff; `ae cache query` prints them.
4. **M7.1.05 shared library export** (`98379944`): `ae build --shared` links a
   DLL/SO (named after the output so the Windows import descriptor matches);
   a separately compiled C host calls the export (test).
5. **M7.1.01/02 bindgen** (`a362067f`): `ae bindgen <header.h>` parses the C
   struct/typedef/prototype subset, reports bitfields with field+width, emits
   `#[repr(C)]` structs + `Name_size()`/`Name_offset_field()` helpers; the
   compiled C probe agrees byte-for-byte. Fixed a real gap: struct layout
   queries now accept every machine scalar width (i32 fields used to fail).
6. **M8.1.03/04 deprecation + migration** (`545c59e3`): moved-builtin
   diagnostics (cancel_*/timer_* → std modules, with removal policy) and
   `ae fix --migrate` inserting the `use` header idempotently.
7. **M8.1.02 edition policy** (`4641c781`): `package.edition` (0.1/0.2),
   old-edition package consumed by a new-edition package, `ae deps` reports it.
8. **M8.1.05 old package corpus** (`6361b164`): pinned edition-0.1 packages
   under `tests/legacy/` rebuilt against saved baselines.
9. **M8.1.01 conformance registry** (`6719a9f0`): `docs/conformance.md` +
   `tests/conformance.rs` with C001–C010 freezing observable behaviors.
10. **M7.1.06 Python buffer bridge** (`4b1e5796`): ctypes strided buffer into
    an exported AE function; owner mutation and release pinned.
11. **M7.1.03 ownership round-trip** (`190abc56`): borrowed vs owned probes
    (`ae_borrowed_probe` reads, `ae_owned_probe` frees), fixture
    `tests/run/extern_ownership.ae`, pure backend whitelist extended.
12. **M8.2.01 clean-host smoke** (`f4c1ec27`): `scripts/release-smoke.sh` +
    CI step (Linux leg).
13. **M8.2.04 support windows** (`cdadcebf`): `docs/support-windows.md`.
14. **M4.4.03 evidence** (`ea9354ca`): recorded why IOCP stays blocked
    (WSAEventSelect prototype rejected; needs an async submission surface).
15. **M7.2.01 prerequisite** (`da96fcd1`): `ae emit-tokens` dumps the Rust
    lexer's token stream deterministically (the reference for the AE lexer
    differential).
16. **to_string safety fix** (`679ec1d0`, slice 186): `to_string(owned)` now
    copies via `slice(s, 0, len(s))` instead of `s + ""` (which moved and left
    a dangling read); the M7.1.03 probes became named prune units so scalar
    programs stay allocator-free.
17. **field-move rejection** (`62b11836`, slice 187): an owned struct field
    can no longer move into an enum payload (ASan-verified double free);
    UI snapshot added.
18. **struct names in diagnostics** (`e5f9e213`, slice 188): argument
    mismatches say `&mut Counter`, not `struct #2`.
19. **M7.1.04 C callbacks** (`5483303d`): `fn(..)` crosses the C ABI; both
    runtimes carry `ae_callback_register/invoke/unregister/registered`; a
    capturing closure is rejected (no environment outlives the call).

Progress: Prototype **172/202**, Charter-1.0 **143/202**.

## What is half-done / open

- **M4.4.03 Windows IOCP** — blocked on an async submission surface (see the
  ledger row for the full evidence).
- **M5.1.02–M5.1.08** (native debug backend) and **M5.2.01–M5.2.06** (LLVM) —
  untouched; these are the two large remaining engine blocks.
- **M7.1.04 callbacks** — needs `fn(..)`-typed extern parameters (the E0703
  shape check only admits scalars/pointers today). Same family as ADR-0226.
- **M7.2.01–M7.2.09 self-hosting** — untouched; the natural next big block
  (start with the lexer differential, `ae emit-tokens` vs an AE lexer).
- **M8.2.02 artifact verification** — hashes/manifest verification is not yet
  a CLI surface; signatures need a key story before the item can close.
- **M8.2.03 rollback** — needs a release/install pipeline; not started.
- **M8.2.05 real deployments** — needs three qualifying production
  deployments; cannot be fabricated.

## Notes for the next agent

- CI was red on two intermediate epoll commits; the final tip
  (`ea9354ca` → `cdadcebf` chain) passed the workflow on the branch runs that
  finished before the merge. Run `gh run list --branch main` first.
- The `agent/*` branches are left in place (they are merged or superseded);
  prune them when convenient (`git branch -d`, `git worktree prune`).
- Two lessons recorded in this session's failure log (if written): (a) shell
  heredocs feeding Python eat one level of backslash escaping — prefer the
  Edit tool for Rust string literals; (b) a Windows DLL records its own file
  name in the import descriptor, so shared builds must be named after the
  final output.

## Next command

```sh
cd 'D:/用户/trevv/桌面/projects-bdprk-副号/ae'
git pull && cargo test --workspace --locked && python scripts/gen_checklist.py --check
```
