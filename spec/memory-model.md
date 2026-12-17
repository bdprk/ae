# Memory Model (S2, first draft)

Status: first draft, 2026-12-01. This chapter describes the memory model of the
implemented language: value classes, ownership and moves, allocation and
release, drop order, and the concurrency surface (`atomic` cells, `shared`
boxes, mutex guards, channels, threads, and tasks). It is grounded in
`docs/resource-model.md`, `spec/concurrency.md`, `spec/destructors.md`, and
ADRs 0205, 0210, 0214-0217, 0236, 0245, and 0250. It does not describe a formal
proof; the implementation is a checked prototype, not a verified compiler.

## 1. Value classes

| Class | Types | Representation | Transfer semantics |
|---|---|---|---|
| Machine scalar | `i8` ... `i64`, `u8` ... `u64`, `isize`, `usize`, `f32`, `f64`, `bool`, `char`, `()` | Inline stack value | Copy |
| Raw pointer | `*const T`, `*mut T` | Address | Copy; no ownership, no borrow tracking |
| Function value | `fn(T, ...) -> R`, a non-capturing closure used as a function value | Code pointer (+ interned signature) | Copy |
| Copy-semantics handle | `atomic`, `shared[T]`, `Arc[T]`, `mutex`, `chan`, `exec`, `pool` | One pointer-sized handle to a process-lifetime allocation | Copy the handle; every copy reaches the same state |
| Owned value | `string`, `Vec[T]`, `Map[K, V]`, user `struct`, user `enum` | Stack handle plus heap buffer / inline fields | Move; exactly one owner; released deterministically |
| Owned runtime handle | `thread`, `guard`, `task_scope` | Owned handle to runtime state | Move; `wait` consumes a thread, a guard unlocks on release |
| Borrow | `&string`, `&Vec[T]`, `&Map[K, V]`, `&Struct`, `&mut Struct`, `&[T]`, `&mut [T]`, `&[T; N]`, generic `&T` | Pointer plus length where needed | Alias for the call/scope; never stored or returned; owns nothing |
| Direct closure | closure literal called directly | No storage: capture names become hidden leading parameters | Not a storable value in this shape |
| Materialized closure | closure passed to `F: Fn/FnMut/FnOnce` or returned via `impl Fn*` | Anonymous environment struct holding captures | Owned environment; escaping frame borrows rejected |

The predicate behind the owned class is `TyKind::owned()` in `crates/ae-ty`:
`string`, `Vec[T]`, `Map[K,V]`, structs, enums, `thread`, `guard`, and
`task_scope`. That predicate is the single source of truth for three decisions:
whether assignment/passing moves, whether scope exit releases, and whether
use-after-move is rejected. [R:memory.value-classes]

### 1.1 Stack and heap

- Every local binding is a stack slot. Scalar values live inline. A `struct`
  value stores its fields inline in declaration order (a pointer field is just
  an 8-byte address); an `enum` stores a tag plus a union of payloads.
- `string`, `Vec[T]`, and `Map[K, V]` values are stack handles pointing at heap
  buffers allocated by the runtime allocator. `Vec` and `Map` elements can
  themselves own storage; release walks them element by element.
- `atomic`, `shared`, `mutex`, `chan`, `exec`, and `pool` values are
  copy-semantics handles to **process-lifetime** allocations. There is no
  reference counting and no explicit free for these handles; a leak check
  reports one retained allocation per handle creation as a documented baseline.
- `thread`, `guard`, and `task_scope` are owned runtime handles. A `thread`
  must be joined (`wait`) or its slot is retained until process exit; a `guard`
  unlocks its mutex on every normal scope exit; a `task_scope` joins its child
  tasks when it leaves scope.

### 1.2 Allocation and allocation failure

Every language-visible owned buffer (`string`, `Vec`, `Map`, and the elements
they own) is allocated through the runtime allocator (`ae_std_alloc` in
generated C; `std/alloc/allocator.ae` is the language-level `Allocator`
contract). The process-lifetime runtime handles (`atomic`, `shared`, `mutex`,
`chan`, `exec`, `pool`) allocate their own backing storage directly and are
never freed. Allocation failure is a terminal trap with a source position
unless the builtin is a fallible `try_*` form, which returns
`Err("out of memory")` as a value. `AE_ALLOC_LIMIT` caps the cumulative bytes
handed out and is used to make allocation-failure paths deterministic; it is a
test hook, not a memory quota. The allocator's budget accounting is atomic so
the limit stays exact under concurrent threads, and a user-substituted allocator
must be thread-safe by contract. [R:memory.allocation]

## 2. Ownership and moves

### 2.1 Move positions

An owned value moves at exactly these syntactic positions:

1. `let x = e;` / `x = e;` when `e` is an owned bare variable.
2. A by-value argument whose parameter type is owned.
3. `return e;` when `e` is an owned bare variable or literal.
4. An owned field initializer in a struct literal.
5. An owned payload in enum construction.
6. `push(v, x)` / `v[i] = x;` for an owned element type: the value is moved in.
7. A struct field write `p.field = value;` consumes an owned right-hand side.
8. `spawn(f)` moves a closure's value captures into the thread.
9. `wait(t)` consumes the thread handle; `guard` and `task_scope` are consumed
   or released by their scope rules.

Map keys are copied by the runtime on insertion, not moved: the caller keeps its
own `string`.

### 2.2 Move state

- The compiler tracks a per-function moved set of `(variable, field path)`
  places. Reading, borrowing, or using a moved place is rejected (E0102);
  assigning a fresh value to the moved variable is the re-initialization
  exception below.
- A branch merge treats a value moved on any path as moved (conservative union).
  A loop body may not move an owned value declared outside the loop unless it
  is re-assigned before the end of the iteration.
- Re-assigning a moved variable is a valid re-initialization: the assignment
  releases the old value if still live and stores the new one. Using the
  assignment destination on its own right-hand side is rejected as a
  same-statement move.
- Partial moves are field-granular for local structs with no `Drop` impl
  (ADR-0250): `let a = p.first;`, `return p.first;`, and the assignment forms
  `dest = source.path;` / `dest.path = source.path;` move that field, forfeit
  it in place, and leave disjoint fields readable. A moved field is never
  released by its old slot; the remaining fields release at scope exit. An
  assignment move snapshots the leaf before releasing the old destination, and
  its source and destination places must not overlap. Moving vector elements,
  moving fields out of a borrowed or `&mut` receiver, and moving a whole struct
  after any field move remain rejected. [R:memory.moves]
- `string`, `Vec`, and `Map` handles are also zeroed at runtime when moved or
  released; a null check before each read is a backstop that reports "use of
  moved ..." and exits 1. Structs and enums have **no runtime sentinel**; their
  safety relies on the compile-time move set. If the compile-time analysis
  misses a use of a moved struct, that is a compiler defect (and the
  interpreter's moved-slot trap is the only backstop in the interpreted path).

## 3. Borrowing

### 3.1 Shared borrows

- `&string` is a view (pointer + length) over a string's bytes.
- `&Vec[T]` and `&Map[K, V]` are read-only views of the container header;
  `&[T]` is a pointer + length slice; `&[T; N]` is a pointer to a fixed array.
- `&Struct` is a pointer to a struct; field reads go through it.
- Borrows are parameter-only or call-argument-only. They cannot be stored in a
  `let`, returned, used as a struct field, or captured across a thread boundary.
  The lifetime of a borrow never exceeds the call or the syntactic construct
  that created it (`for`-in container borrow, `match` subject, view binding).
- Multiple shared borrows of one base may coexist. While a borrow is live the
  base cannot be moved, written as a whole, or mutated in place; field-granular
  views (ADR-0205 L2) only freeze the fields they actually view.
- Views bind once: a view binding must be `let` (never `var`) and cannot be
  reassigned.

### 3.2 Exclusive borrows

- `&mut Struct` and `&mut [T]` are call-scoped exclusive borrows. The lender
  must be a `var` binding; the callee writes through the pointer; no other
  borrow of the same root may be live in the same statement; a `&` borrow never
  upgrades to `&mut`.
- A `&mut` lending call is a release site for views of the lent struct's bytes:
  a view read after the call is rejected if the view may still be live. The NLL
  last-use region decides the allowed ordering; left-to-right evaluation means a
  read before the call sees the old bytes and a read after the call is the
  conflict.
- `&mut` on a non-struct, on a temporary, or on a field is rejected in the
  current surface; `&mut v[i]` is rejected.

### 3.3 Lifetime rule

Safe AE has no lifetime annotations because borrows cannot escape their frame:
a borrow cannot be returned, stored, or put in a container. The compiler
therefore proves only "the borrow does not outlive the source", using the
call/scope boundary rather than a general lifetime calculus. Raw pointers are
outside this rule entirely: they are untracked addresses, and their use is
`unsafe` (see `spec/undefined-behavior.md`). [R:memory.borrowing]

## 4. Release and drop order

### 4.1 Release points

| Point | Values released |
|---|---|
| End of block | Owned locals of that block, in reverse declaration order |
| Normal function exit | Owned parameters, plus any remaining live locals |
| `return e;` | All live owned locals except the value moved out through `e` |
| `?` failure path | All live owned locals, then the result value is returned |
| `break` / `continue` | Owned values declared inside the loop body; outer values unaffected |
| End of each loop iteration | That iteration's body locals |
| `x = e;` overwrite | The old value of `x` before storing the new one |
| `p.f = e;` / `v[i] = e;` | The old field/element before storing |
| `exit(code);` | Every live owned value, after stdout is flushed |

### 4.2 Drop order

- **Locals**: reverse declaration order (the last declared owned local is
  released first). This is frozen by conformance case C010: with `let a` then
  `let b`, the observable destructor order is `b`, then `a`.
- **Struct fields**: after the struct's own destructor `drop(&mut self)` runs,
  the compiler releases owned fields in **declaration order**. A moved field is
  skipped; its new owner releases it.
- **Enum payloads**: the active variant's payloads release in declaration
  order; a moved payload is skipped.
- **Temporaries**: released at the end of the statement that produced them,
  after the statement's other effects.
- **Parameters**: owned parameters are released at function exit in reverse
  parameter order, after locals.
- **User destructor**: `fn drop(&mut self)` runs at most once, before the
  automatic field releases. It cannot be called directly and cannot be marked
  `pub`. A trap inside a destructor terminates the process immediately; there
  is no unwinding and no recovery. [R:memory.release-drop]

### 4.3 Drop elaboration

The compiler attaches a conservative release list to every point where storage
leaves scope, then `drops.rs` refines it over the MIR block graph. Per block and
per owned slot it computes `Live` (every incoming path holds a value), `Uninit`
(no path wrote), `Dropped` (every path moved/released), or `Mixed` (paths
disagree). `Live` releases are kept, `Uninit`/`Dropped` releases are removed,
and `Mixed` releases are kept because each moved-from slot is zeroed: the
idempotent release frees on the path that still holds a value and is a no-op on
the others. A struct with a user `Drop` impl carries a hidden boolean liveness
field in its generated C layout: release returns immediately when the flag is
false, clears it, then calls `drop(&mut self)` and releases the fields; forfeit
clears the flag without running the destructor. That is the runtime drop flag
described in `spec/destructors.md` §4. A struct without a user `Drop` impl uses
the zeroed-slot/idempotent-release convention and needs no flag.

### 4.4 Termination and cleanup

Runtime failures (`overflow`, `division by zero`, out-of-bounds indexing,
UTF-8 boundary split, allocation failure, use of a moved string/vector/map)
print `ae:<line>:<column>: <message>` and exit 1. They do **not** run destructors
or unwind the stack; the operating system reclaims process memory. A normal
`exit(code)` is different: it flushes stdout and releases every live owned
value before terminating. A destructor trap aborts immediately.

## 5. Concurrency memory model

This section describes the implemented concurrency surface. It is not a model
for a future async runtime or for user-defined synchronization primitives.

### 5.1 Threads and happens-before

- `spawn(f)` creates a thread whose captures are moved in. The spawn operation
  and the thread start form a happens-before edge: writes performed before
  `spawn` are visible to the new thread.
- `wait(t)` joins the thread and returns its owned result; the join is a
  happens-before edge: all writes performed by the thread before it ends are
  visible to the waiter after `wait`.
- A thread boundary accepts owned values only. Views, borrows, and raw pointers
  are rejected at `spawn`; a raw pointer captured inside an `unsafe`-constructed
  closure carries the `spec/undefined-behavior.md` obligation.
- A failed thread records its diagnostic on its handle; `wait` reports it and [R:memory.concurrency-memory]
  exits 1 after the join. The main thread is unchanged.

### 5.2 `atomic` cells

- `atomic` is a copy-semantics handle to one process-lifetime `_Atomic int64_t`
  cell. Copying the handle (assignment, argument passing, `spawn` capture)
  copies the pointer; every copy reaches the same cell.
- The whole operation set is sequentially consistent (`memory_order_seq_cst`):
  - `cell_new(v) -> atomic`
  - `cell_load(a) -> i64`
  - `cell_store(a, v)`
  - `cell_add(a, v) -> i64` (atomic fetch-add; returns the previous value)
  - `cell_cas(a, expect, new) -> bool` (strong compare-exchange)
- There is no ordering parameter in v1 and no weaker order. All cell operations
  are atomic; a cell cannot be accessed non-atomically through the language, so
  atomic-cell accesses never form a data race.
- Cells are never freed. A leak check reports retained cells as a documented
  baseline.

### 5.3 `shared` boxes, mutexes, and guards

- `shared[T]` (spelled `Arc[T]` in the 1.0 alias) is a copy-semantics handle to
  one process-lifetime box holding a copy-semantics `T` (`i64`, `bool`, `f64`,
  or `atomic` in v1). `shared_new(v)` allocates the box; `shared_get(s)` copies
  the stored value out; `shared_set(s, v)` stores a new value.
- `shared_set` is a statement that requires a live, unmoved `guard` in the same
  body: `shared_set` without `mutex_lock(...)` in scope is a compile-time error.
- `mutex` is a copy-semantics handle to an OS mutex. `mutex_lock(m)` returns an
  owned `guard`; the guard unlocks on every normal scope exit (fallthrough,
  `return`, `break`, `continue`) through the standard release path. A guard
  cannot be captured by `spawn`; a guard is not copyable.
- The mutex/guard pair orders accesses: an unlock happens-before a subsequent
  successful lock of the same mutex, so a `shared_set` under one guard is
  ordered before a later read under another guard.
- **Implementation note.** `shared_get` is currently a plain copy from the box
  and the checker does not require a guard for it. Racing a `shared_get` with a
  `shared_set` on the same box is therefore a data race (undefined behavior).
  The safe pattern is to read a mutable `shared[T]` only while holding the
  guard, or to use `shared[atomic]` with `cell_load`. This gap is a checker
  limitation, not a permission.

### 5.4 Channels

- `chan` (spelled `Chan[T]` for `T = i64` in this rung) is a copy-semantics
  handle to one process-lifetime channel.
- `chan_new(cap)`: `cap == 0` creates a rendezvous channel; `cap > 0` creates a
  bounded ring buffer.
- `chan_send(ch, v) -> bool` blocks while full (or until a receiver arrives for
  a rendezvous channel) and returns `true` when delivered or buffered, `false`
  if the channel is closed (including while the sender is parked).
- `chan_recv(ch) -> i64` blocks while empty. After `chan_close(ch);`, buffered
  values drain in FIFO order; once empty, `chan_recv` returns `0` without
  blocking.
- `chan_try_send(ch, v) -> bool` is the non-blocking offer; `chan_select(c1, c2)`
  polls two channels and reports which arm is ready; a closed arm wins over a
  merely buffered value, and a value consumed by the caller is not consumed by
  the select itself.
- The channel state is protected by an internal mutex/condition variable. A
  successful send synchronizes with the matching receive: the received `i64`
  and all writes before the send are ordered before the code after the receive.
  The payload is `i64` and is copied under that synchronization; no heap
  ownership crosses a channel in v1.

### 5.5 Tasks and pools

- `exec` is a copy-semantics handle to a single-worker deterministic FIFO
  executor. `task_spawn(ex, closure)` enqueues a zero-parameter `i64`-returning
  task; value captures move at the spawn site; `exec_run(ex)` runs tasks to
  completion in FIFO order and returns the count. `task_yield()` suspends the
  running task and requeues it at the tail; live locals survive the yield.
- `task_scope` is an owned handle whose child tasks are joined when the scope
  exits. `pool` is a multi-worker work-stealing pool; every spawned task runs
  exactly once. A pool's workers are threads, so the same data-race rules
  apply; `exec` tasks are single-threaded and only yield cooperatively.

### 5.6 Data-race definition

A **conflicting access** is a pair of accesses to the same memory location
where at least one is a write. Two accesses are **concurrent** when neither
happens-before the other. A **data race** is a conflicting access pair where at
least one access is non-atomic. A data race is undefined behavior.

Happens-before is established by:

1. program order within one thread;
2. thread creation (`spawn`) and thread join (`wait`);
3. mutex unlock followed by a later lock of the same mutex (and guard release
   on scope exit);
4. the total order of sequentially consistent atomic operations (a load that
   observes a store is ordered after it);
5. a channel send matching the receive that observes it;
6. task handoff in the single-worker FIFO executor (one task runs at a time).

Safe AE is intended to be data-race-free: owned values move across threads,
shared mutable state is either an `atomic` cell (all accesses seq_cst) or a
`shared` box mutated only under a live guard. The `shared_get` gap in §5.3 is
the one exception in the current implementation; programs must not exploit it,
and a future checker pass is expected to require the guard for reads as well.
Unsafe code that creates a data race is undefined behavior even if the race is
"benign" on the current platform.

## 6. What this model does not promise

- No garbage collector, no tracing, no reference counting for ordinary owned
  values.
- No stack unwinding. A runtime trap leaves live owned values unreleased; the OS
  reclaims process memory, and a destructor trap aborts immediately.
- No cross-function lifetime checking or general alias analysis. Borrows cannot
  escape by construction; views are read-only; raw pointers are outside the
  tracked world.
- No runtime sentinels for structs and enums; their move safety is
  compile-time-only.
- No memory reclamation for process-lifetime handles (`atomic`, `shared`,
  `mutex`, `chan`, `exec`, `pool`); a leak check reports them as a documented
  baseline, not as an error.
- No formal proof. The rules in this chapter are the contract the tests pin;
  they are not a machine-checked model.
