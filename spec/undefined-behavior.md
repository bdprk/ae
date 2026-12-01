# Undefined Behavior (S2, first draft)

Status: first draft, 2026-12-01. This chapter lists the behavior the language
does not define, separates safe-code guarantees from unsafe obligations, and
states which failures are **traps** (defined terminations) rather than
undefined behavior. It is grounded in `spec/unsafe.md`, `spec/destructors.md`,
`spec/memory-model.md`, ADR-0207, ADR-0210, ADR-0214, and the runtime
implementation in `crates/ae-codegen-c/src/runtime.rs`.

## 1. What undefined behavior means

A program with undefined behavior (UB) has no meaning under this specification.
The compiler, the generated C, and the interpreter are allowed to assume UB
never occurs; an optimizer may therefore remove or transform code in ways that
are not traceable to the source. UB is not a diagnostic, not a trap, and not a
guarantee of an exit code.

Safe AE is meant to make UB unreachable: every operation a safe program can
spell either has defined semantics or terminates with a trap. If a safe program
reaches any item in §3, that is a **compiler defect** with the same severity as
a borrow-checker false negative, not a permission granted to the program. The
`unsafe` surface is the explicit exception: its operations are available only
inside `unsafe {}` or an `unsafe fn`, and the author of that block owes the
preconditions in §4.

### 1.1 Traps are not undefined behavior

The following outcomes are defined and observable; they are **not** UB:

| Trap | Trigger |
|---|---|
| `integer overflow` | signed integer `+`, `-`, `*`, unary `-`, `abs`-like checked operations, or a checked conversion outside range |
| `division by zero` / `remainder by zero` | integer `/` or `%` with a zero divisor; integer `MIN / -1` and `MIN % -1` |
| `f64 division by zero` / `f32 division by zero` | float `/` with a zero divisor |
| `shift count out of range` | shift by a negative count or a count at least the operand width |
| `index out of bounds` | array/vector/slice read or write outside `0..len` |
| `string index splits a UTF-8 character` | `slice`/`slice_view` boundary inside a multi-byte character |
| `slice range out of bounds` | `&v[start..end]` with `start > end` or `end > len` |
| `out of memory` | allocator limit or real allocation failure on a non-fallible path |
| `use of moved ...` | runtime null-handle backstop for a moved/released string, vector, or map |
| `assertion failed` | `assert(false)` |
| `unreachable` / internal trap | an invariant the compiler proves cannot hold; still a defined termination |

All traps print `ae:<line>:<column>: <message>` to stderr and exit 1 (a child
thread records the trap and reports it at `wait`). Traps do not unwind and do
not run destructors; process memory is reclaimed by the OS. `exit(code)` is a
defined termination that flushes stdout and releases live owned values. [R:ub.definition-traps]

Traps are the language's answer to *checked* failures. UB is reserved for
operations the checker cannot prove and that `unsafe` unlocks.

## 2. Safe-code guarantees

A safe program has these guarantees. Each one is a promise the implementation
must keep; if a safe program can violate it, the compiler is wrong.

1. **No dangling or null references.** A borrow parameter always points at a
   live value. Borrow parameters cannot be stored in variables, returned, put in
   fields, or captured by threads; view bindings (`slice_view`, `tokenize`) are
   the dedicated read-only spellings whose lifetime ends with their scope or
   last use.
2. **No use of moved values.** The move checker rejects a read, borrow, field
   access, receiver use, or pass-by-value of a moved place (E0102). String,
   vector, and map handles additionally carry a runtime null check; structs and
   enums rely on the compile-time check.
3. **No uninitialized reads.** A local must be initialized before use; a moved
   value must be re-initialized before use; partial moves leave only the moved
   field invalid.
4. **No out-of-bounds memory through safe operations.** Indexing a vector,
   array, or slice is bounds-checked against the current length in every build
   mode; a slice window is checked at the call site. Safe code has no pointer
   arithmetic.
5. **No double release.** Owned values have exactly one owner; release is
   deterministic and idempotent; a moved value is never released by its old
   slot; the runtime zeroes handles after release.
6. **No data races in the sanctioned concurrency surface.** Thread boundaries
   accept owned values only; shared mutation is through `atomic` cells (all
   seq_cst) or `shared` boxes written under a live mutex guard. The
   `shared_get` exception in `spec/memory-model.md` §5.3 is a checker gap, not
   a permission.
7. **No unchecked FFI.** Every `extern "C"` call and every `unsafe fn` call
   requires an enclosing `unsafe` block; owned types cannot cross the C ABI;
   a non-`#[repr(C)]` struct cannot cross by value.
8. **Arithmetic is checked.** Overflow, division by zero, `MIN / -1`, and
   invalid shift counts trap rather than wrap. `wrapping_*`, `saturating_*`,
   and `checked_*` are the explicit opt-outs. [R:ub.safe-guarantees]

The guarantee is not a formal proof: the implementation is a tested prototype.
Where this chapter says "safe code cannot", the intended meaning is "the
checker is required to reject every safe spelling that would reach it". The
known implementation gaps are listed in §7.

## 3. The complete UB list

The list is grouped by the obligation an `unsafe` author must satisfy. "Raw
access" below means any of `p.deref()`, `*p = v`, `ptr_write(p, v)`,
`ptr_drop_in_place(p)`, or a read/write through a pointer obtained from a C
function.

### UB-1: Invalid pointer dereference

Reading or writing through a raw pointer that is null, dangling, wild, or whose
provenance does not name a live object is undefined behavior. A pointer is
usable only when all of the following hold:

1. **Origin.** It came from `&v as *const T` / `&mut v as *mut T` on a live
   binding of type `T`, from a C pointer received through `extern "C"`, or from
   `offset`/`byte_offset`/an explicit pointer cast applied to such a pointer.
2. **Extent.** The address and the `c_size_of[T]()` bytes after it lie inside
   the same allocation (or the same live local) that the origin named.
   `offset(n)` and `byte_offset(n)` are unchecked; keeping the result inside
   that extent is the caller's obligation.
3. **Alignment.** The address is a multiple of `c_align_of[T]()` (8 for `i64`,
   `f64`, and pointers; 1 for `bool`; the maximum field alignment for a
   `#[repr(C)]` struct).
4. **Initialization and aliasing.** The bytes hold a value of `T` written
   earlier, and no tracked borrow that overlaps them is live at the access.

Breaking any of the four is UB. The compiler rejects `&owned as *const T`, so a
safe spelling cannot create a pointer to an owned value; the interpreter's
moved-slot trap is a backstop, not a language guarantee for compiled code.

### UB-2: Out-of-bounds pointer arithmetic

`p.offset(n)` (elements) and `p.byte_offset(n)` (bytes) do not check bounds.
An address beyond the originating allocation (other than the singular
one-past-the-end position) is not a valid pointer, and a dereference of any
address outside the allocation is UB even if the bytes happen to be mapped. A
one-past-the-end address may be formed but never loaded from or stored through;
the language does not define pointer arithmetic beyond that point.

### UB-3: Misaligned access

A read or write through an unaligned typed pointer is UB. Taking `&v` supplies
the alignment; arithmetic and C-supplied pointers can break it. Nothing checks
alignment at runtime, so the `unsafe` block owes rule 3 of UB-1. [R:ub.pointer-ub]

### UB-4: Uninitialized memory

Reading a value from uninitialized memory is UB. This includes:

- an `ae_std_alloc` block before the first `ptr_write`/store;
- a stack slot through a pointer before the slot is initialized;
- `ptr_drop_in_place` on a slot that never held a value;
- any read of padding bytes as if they were a value.

Safe locals are always initialized before use; the obligation appears when raw
memory is created or handed to `unsafe` code.

### UB-5: Aliasing violations

The language's aliasing rules are UB when broken through raw access:

- Two live `&mut T` to the same place, or a live `&mut T` and any overlapping
  read/write, are UB.
- A raw read or write that overlaps a live tracked borrow (shared or mutable)
  is UB. `spec/unsafe.md` §2.4 requires "no tracked borrow that overlaps them
  is live at the access".
- Writing through `*mut T` while a `&T`/`&mut T` derived from the same place is
  live, or reading through a pointer while the owner is mutating the place, is
  UB.
- `ptr_drop_in_place(p)` requires that `p` is non-null, aligned, points to a
  valid initialized `T`, and is **not aliased**.
- `ptr_write(p, v)` transfers ownership into the slot; the slot must be a legal
  destination (uninitialized or a slot whose old value is intentionally
  forfeited). Writing over a slot the compiler still owns can double-release
  the old value.

The borrow checker enforces these rules in safe code; `unsafe` is where the
author takes them over.

### UB-6: Use after free / double free

Freeing an allocation twice, releasing a pointer that did not come from the
allocator, reading or writing memory after its owning value was released, or
dropping a value the compiler will also drop are all UB. Safe code releases
each owned value exactly once; a raw pointer that aliases an owned value is
rejected at the declaration (`&owned as *const T`) precisely to keep this
reachable only through `unsafe`/FFI.

### UB-7: Use of a moved value through a pointer

A pointer whose origin binding was moved or released is dangling; reading or
writing through it is UB. The interpreter traps "reading through a pointer to a
moved value" as a backstop, but compiled code has no such check. The same rule
applies to a `*mut string` view: after the string is moved or released, the
view is invalid. [R:ub.memory-ub]

### UB-8: Data race

A data race is a conflicting pair of accesses (same memory location, at least
one write) that are not ordered by happens-before, where at least one access is
non-atomic. Data races are UB. The safe concurrency surface (atomic cells,
mutex-guarded shared boxes, channel operations, thread join) establishes the
happens-before edges listed in `spec/memory-model.md` §5.6. A race introduced
through raw pointers, FFI, or the `shared_get` gap is UB regardless of whether
it appears benign on the current hardware. [R:ub.data-race]

### UB-9: Invalid pointer provenance through integers

`p as usize` and `usize as *const T` are safe casts, but using the result to
access memory is `unsafe` and is defined only when the address still lies
inside the original allocation and the pointee is live, aligned, initialized,
and unaliased (UB-1). An address fabricated from an unrelated integer, or one
that has escaped its allocation, is not a valid pointer.

### UB-10: FFI ABI mismatch

Calling a C function through a signature that does not match its definition, or
defining an `extern "C"` export whose signature does not match the caller's
declaration, is UB. Additional obligations:

- Only C-ABI-shaped types may cross: the implemented scalar set, `*const T` /
  `*mut T`, `#[repr(C)]` structs by value, and borrowed `&[i64; N]`-style
  arrays. Owned strings, vectors, maps, enums, and closures with captures do
  not cross.
- A struct crossing by value must be `#[repr(C)]` with a non-empty field list;
  a non-`#[repr(C)]` struct is rejected at the declaration (E0703).
- The C side must not retain a pointer past the call unless the AE side
  explicitly transferred ownership of that allocation; it must not free memory
  it does not own; it must not call back into AE with a different signature.
- A C longjmp/exception/`panic` must not cross an AE frame; there is no
  unwinding support. An AE trap inside a `#[no_mangle]` exposure aborts the
  process.
- A C thread that calls an AE `Drop` or allocator entry point must honor the
  same thread contract as the AE runtime (see UB-12).

### UB-11: `ptr_drop_in_place` preconditions

`unsafe { ptr_drop_in_place(p) }` runs `T`'s destructor and drops its owned
fields in place. Calling it on an uninitialized slot, an already-dropped slot,
an unaligned or aliased pointer, or a pointer whose pointee is not `T` is UB.
It does not free the backing allocation; the allocation must be freed
separately through the allocator contract.

### UB-12: Allocator contract violation

The `Allocator` trait (`std/alloc/allocator.ae`) and the `ae_std_*` bridge
require that a substituted allocator:

- returns memory aligned for the requested type and at least the requested
  size;
- accepts `free` only for pointers it returned, exactly once;
- is thread-safe if any thread may allocate (the budget accounting is atomic
  and threads share the allocator);
- does not unwind or longjmp through an AE frame.

Violating the contract is UB. A custom allocator installed after any thread has
started is not permitted; install it before `spawn`.

### UB-13: Invalid `shared`/`mutex`/`chan` handle use

The handle types have no public constructor other than `shared_new`,
`mutex_new`, `chan_new`, and copies of those handles. Fabricating a handle
through FFI/raw memory and passing it to `shared_get`, `shared_set`,
`mutex_lock`, `chan_send`, `chan_recv`, `chan_close`, or `chan_select` is UB
because the runtime dereferences a pointer the language did not create.

### UB-14: Runtime state corruption through `ptr_write`/`ptr_drop_in_place`

Writing an object into memory the runtime still tracks as a live owned value,
or dropping an object the runtime still owns, corrupts the runtime's ownership
state and is UB (a special case of UB-5/UB-6). The `unsafe` block owns the
decision that the slot is free or that ownership has been transferred. [R:ub.ffi-abi-allocator-handles]

## 4. Safe-code status and unsafe obligations

| Item | Safe code status | Unsafe obligation |
|---|---|---|
| UB-1 invalid pointer | Impossible: no pointer dereference in safe code; `&owned as *const T` rejected | Origin, extent, alignment, initialization, aliasing |
| UB-2 out-of-bounds pointer | Impossible: safe code has no pointer arithmetic | Keep every address inside the origin allocation |
| UB-3 misaligned access | Impossible: safe references are aligned | Check `c_align_of[T]()` after arithmetic/C input |
| UB-4 uninitialized read | Rejected: locals must be initialized | Initialize every slot before reading or dropping |
| UB-5 aliasing | Enforced by borrow checker (shared/mutable rules, NLL) | No overlapping raw access with a live borrow; no two live `&mut` |
| UB-6 use-after-free/double free | Deterministic single release, idempotent handles | Never free twice, never use a released pointer, never release a compiler-owned slot |
| UB-7 use of moved value | Rejected E0102; string/vec/map runtime trap backstop | Do not keep a pointer to a value that may move/release |
| UB-8 data race | Prevented on the sanctioned surface (atomic/guard/channel); `shared_get` gap noted | Use seq_cst atomics, guards, or channels; no unsynchronized shared writes |
| UB-9 integer provenance | `as` casts are defined; no pointer access | The address must still name the original live object |
| UB-10 FFI ABI | `extern "C"` calls require `unsafe`; owned types rejected; `#[repr(C)]` enforced | Match the real C signature and ownership/lifetime/thread contract |
| UB-11 `ptr_drop_in_place` | Not reachable (unsafe-only) | Non-null, aligned, initialized, unaliased, exactly once |
| UB-12 allocator contract | The default allocator satisfies it | A substitute must satisfy alignment/size/thread/ownership rules |
| UB-13 invalid handles | Handles only come from constructors/copies | Never fabricate or reinterpret a handle |
| UB-14 runtime state corruption | Compiler owns tracked slots; safe code cannot write them raw | Only write/drop slots the runtime does not own |

## 5. FFI constraints in one view

- `extern "C" fn name(params) -> T;` declares a link-time symbol; calling it
  requires `unsafe`. `#[no_mangle] extern "C" fn name(...) { ... }` exposes an
  AE function as a C symbol; its body is safe code.
- `#[repr(C)]` fixes declaration order, natural alignment, and trailing
  padding. It is required for every struct crossing the C ABI by value; empty
  structs are not a portable C11 type and are rejected.
- `c_size_of[T]()`, `c_align_of[T]()`, and `c_offset_of[T]("field")` are
  compile-time queries that pin the layout; `c_offset_of` is limited to
  `#[repr(C)]` structs. These queries do not establish allocator compatibility
  or container soundness.
- A `#[no_mangle]` name that collides with another symbol is a link error, not
  UB; the fix is a unique symbol name.
- The C side must not assume it may free AE-owned memory, retain a borrowed
  pointer, call an AE function from a signal handler, or unwind through an AE
  frame. Those cases are UB or a runtime abort depending on the path.

## 6. Where the boundary is enforced

- `unsafe {}` and `unsafe fn` gate raw dereference, pointer store, pointer
  arithmetic, `ptr_write`, `ptr_drop_in_place`, and calls to `unsafe fn` or
  `extern "C"` declarations (E0700/E0701).
- An `unsafe fn` requires a doc comment naming its preconditions (E0704). The
  comment's truth is not machine-checked; it is the author's contract.
- An `unsafe` block with no unchecked operation warns `unnecessary unsafe`
  (W0702; advisory, compilation succeeds).
- The borrow checker continues to check inside `unsafe` blocks. Creating a
  reference from a pointer re-enters the tracked world; the usual rules apply.

## 7. Known implementation gaps

The following are limitations of the current implementation, not permissions:

1. **`shared_get` is not guard-checked.** `shared_set` requires a live mutex
   guard, but `shared_get` reads the box without synchronization. Racing
   `shared_get` with `shared_set` is a data race (UB-8). Safe code must use a
   guard on both sides or use `shared[atomic]`/`cell_load`.
2. **Structs and enums have no runtime move sentinel.** Their safety rests on
   the compile-time move set; a missed use is a compiler defect, not defined
   behavior.
3. **No formal proof.** The borrow checker and move analysis are tested against
   the corpus but not machine-verified.
4. **The interpreter does not model every unsafe operation.** Pointer
   arithmetic and extern calls trap as unsupported in the interpreter; the
   compiled path is the authority for those programs.
5. **Process-lifetime handles are never freed.** `atomic`, `shared`, `mutex`,
   `chan`, `exec`, and `pool` retain their allocations; a leak check reports
   them as a documented baseline. This is a leak, not UB.

Any new UB that a safe spelling can reach is a security bug; report it and fix
the checker before documenting a workaround.
