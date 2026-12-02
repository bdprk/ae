# Security Audit: `unsafe`, `extern "C"`, and Runtime Memory/FFI Boundaries (P8.3)

This report audits every `unsafe` block, `unsafe fn`, `extern "C"` declaration, raw-pointer operation, and C runtime memory/FFI boundary across `std/`, `crates/ae-codegen-c/src/runtime/`, and `crates/`.

## 1. Executive Summary

| Surface | Count / Status | Notes |
|---|---|---|
| `unsafe` blocks in `std/` | **13** across 4 files | `std/alloc/allocator.ae` (4), `std/alloc/box.ae` (4), `std/alloc/rc.ae` (3), `std/std/sync/bits.ae` (2) |
| `unsafe fn` definitions in `std/` | **0** | All `std/` APIs expose safe wrappers around internal `unsafe {}` blocks |
| `extern "C"` declarations in `std/` | **6** across 2 files | `std/alloc/bridge.ae` (4 allocator symbols), `std/std/sync/bits.ae` (2 float-bit symbols) |
| Safe functions returning raw pointers in `std/` | **5** | `allocator_alloc`, `SystemAllocator::allocate`, `allocator_allocate`, `box_slot`, `rc_slot` (dereferencing requires `unsafe` at call site) |
| Rust `unsafe` in `crates/` | **0** | Zero Rust `unsafe` blocks/functions; `#![forbid(unsafe_code)]` enforced in `ae-lsp` and `ae-query` |
| C runtime files | **2** | `crates/ae-codegen-c/src/runtime/base.c` (252 lines) and `core.c` (4063 lines) |

All `std/` `unsafe` usage is confined to two narrow layers:
1. **Heap allocation and smart-pointer primitives (`std/alloc/`)**: `allocator.ae`, `box.ae`, `rc.ae`, and `bridge.ae`.
2. **Bit-preserving `f64` <-> `i64` transport (`std/std/sync/bits.ae`)**: used by `Chan[f64]` and `Mutex[f64]` over the `i64` runtime families.

## 2. File-by-File Audit

### 2.1 Standard Library (`std/`)

| File | Symbol(s) & Lines | Kind | Safety Invariant | 1.x Hardening Notes |
|---|---|---|---|---|
| `std/alloc/bridge.ae` | `ae_std_alloc` (L10), `ae_std_free` (L11), `ae_std_alloc_aligned` (L15), `ae_std_free_aligned` (L16) | `pub extern "C" fn` (4) | `size >= 0`; `ae_std_alloc` pairs only with `ae_std_free`; `ae_std_alloc_aligned` pairs only with `ae_std_free_aligned` (header-stored base pointer). | `pub` declarations unify symbol resolution across `box.ae`, `rc.ae`, and `allocator.ae`. Never mix aligned/unaligned free functions. |
| `std/alloc/allocator.ae` | `allocator_alloc` (L37–41), `allocator_free` (L46–50), `SystemAllocator::allocate` (L53–58), `SystemAllocator::deallocate` (L60–65) | `unsafe {}` blocks (4) | `allocator_alloc` / `allocate` return an uninitialized `*mut i64` owned by caller, aligned to at least `sizeof(void*)` and rounded up to power of two. `allocator_free` / `deallocate` require a pointer previously returned by `ae_std_alloc_aligned` (or NULL) released at most once. | Add `#[must_use]` / linear handle tracking if 1.x introduces non-`Copy` raw-block tokens; current `*mut i64` relies on caller discipline. |
| `std/alloc/box.ae` | `box_new` (L23–29), `box_get` (L33–37), `box_take` (L48–54), `box_free` (L59–65); plus safe `box_slot` (L43–45) | `unsafe {}` blocks (4); raw ptr return (1) | `box_new` allocates `c_size_of[T]()` bytes via `ae_std_alloc` and initializes the slot with `ptr_write(raw, val)` (transferring ownership). `box_get` dereferences a live, initialized slot (`Copy` or view). `box_take` moves out and frees slot without dropping pointee. `box_free` runs `ptr_drop_in_place(b.ptr)` before `ae_std_free`. | No implicit `Drop` on `Box[T]` in 1.0: forgetting `box_free`/`box_take` leaks the slot. `box_slot(&b)` returns `*mut T` safely; dereferencing it requires `unsafe` and must not outlive `b`. |
| `std/alloc/rc.ae` | `Rc[T]::drop` (L25–33), `rc_new` (L37–44), `rc_get` (L53–57); plus safe `rc_slot` (L68–70) | `unsafe {}` blocks (3); raw ptr return (1) | `rc_new` allocates `cell_new(1)` atomic refcount and `c_size_of[T]()` slot, initialized via `ptr_write`. `rc_clone` atomically increments via `cell_add(r.refs, 1)`. `drop` decrements via `cell_add(self.refs, -1)` (`seq_cst`); only when `previous == 1` does it call `ptr_drop_in_place(self.slot)` and `ae_std_free`. | `refs` (`ae_atomic`) is a process-lifetime C11 `_Atomic int64_t *` allocation intentionally exempted from per-object free. Keep `Rc[T]` `T` payloads free of cycles (no `Weak[T]` cycle-breaker). |
| `std/std/sync/bits.ae` | `ae_f64_bits` (L10), `ae_bits_f64` (L11), `f64_to_bits` (L13–17), `bits_to_f64` (L19–23) | `extern "C"` (2), `unsafe {}` blocks (2) | Pure value-to-value bit reinterpretation (`memcpy` between `double` and `int64_t` in `base.c`). No pointers cross the boundary; preserves NaN bit patterns. | Compiled C backend only; interpreter rejects these `extern "C"` calls as unsupported. |

### 2.2 Compiler & Tooling Crates (`crates/`)

| Crate / File | Attribute / Status | Notes |
|---|---|---|
| `crates/ae-lsp/src/lib.rs:7` | `#![forbid(unsafe_code)]` | Language server crate forbids all Rust `unsafe`. |
| `crates/ae-query/src/lib.rs:7` | `#![forbid(unsafe_code)]` | Incremental query engine forbids all Rust `unsafe`. |
| All other `crates/*` | 0 Rust `unsafe` sites | Verified via `git grep` across `crates/`: all `unsafe` matches are either comments, compiler diagnostic/lowering logic for `.ae` `unsafe`, or `.ae` test source strings. |

### 2.3 C Runtime Memory & FFI Boundaries (`crates/ae-codegen-c/src/runtime/`)

| File | Boundary / Symbol(s) | Safety Mechanism & Invariant | 1.x Hardening Notes |
|---|---|---|---|
| `base.c` | `ae_std_alloc` (L210–215), `ae_std_free` (L216–222) | Rejects `size < 0` and NULL `malloc` via `ae_fail_at("out of memory", line, column)`. Allocates `size + 1` bytes to guarantee non-NULL even for `size == 0`. | Caller must pair every non-NULL block with `ae_std_free` at most once. |
| `base.c` | `ae_std_alloc_aligned` (L227–247), `ae_std_free_aligned` (L248–252) | Clamps alignment to `>= sizeof(void*)` and rounds up to power of two with shift-overflow guard (`power > SIZE_MAX >> 1u`) and addition-overflow guard (`SIZE_MAX - alignment - sizeof(void*) - 1u`). Stores base pointer at `((void **)aligned)[-1]` for portable freeing. | Portable replacement for `aligned_alloc`/`_aligned_free`. Never pass `ae_std_alloc` pointers to `ae_std_free_aligned` or vice versa. |
| `base.c` | `ae_f64_bits` (L135–139), `ae_bits_f64` (L140–144) | Fixed-size `memcpy` between `double` and `int64_t` (avoids strict-aliasing UB). | Sound for any 64-bit IEEE-754 bit pattern. |
| `base.c` | `ae_f64_div`, `ae_f32_div`, `ae_f64_from_i64`, `ae_u32_to_char` (L116–152) | Fail-closed numeric/char guards: trap on division by zero, `i64 -> f64` precision loss (`> 2^53`), and surrogate/out-of-range Unicode scalars. | Preserves deterministic trap semantics across platforms. |
| `base.c` | `ae_callback_probe`, `ae_callback_register/invoke/unregister` (L163–185), `ae_borrowed_probe`, `ae_owned_probe` (L190–200) | Test/probe FFI bridge: only non-capturing closures convert to `fn(..)` function pointers; `ae_callback_invoke` traps if `ae_callback_slot == NULL`; `ae_owned_probe` frees caller-transferred `ae_std_alloc` buffer. | Restricted to explicit runtime extern allowlist; unsupported externs fail at compile time. |
| `core.c` | `ae_alloc_try` & `AE_ALLOC_LIMIT` (L7–29) | Atomic (`_Atomic`) allocation budget check with `atomic_exchange` one-time `getenv("AE_ALLOC_LIMIT")` initialization and rollback on OOM. | Diagnostic OOM testing mechanism; prevents concurrent first-alloc `getenv` races. |
| `core.c` | `ae_str` (`ae_str_alloc`, `ae_str_release`, `ae_str_take`, `ae_str_view`, L1–75) | Explicit `owned` boolean distinguishes owned heap buffers from borrowed `StrView` slices; `ae_str_take` zeroes source slot to prevent double-free. | Keep `owned == false` for all arena/view slices. |
| `core.c` | `ae_vec` (`ae_vec_reserve`, `ae_vec_at`, `ae_array_index`, L155–210) | Geometric growth checks `cap > INT64_MAX / 2` and `cap > SIZE_MAX / elem_size`; `ae_vec_at` and `ae_array_index` bounds-check every dynamic index via `ae_fail_at`. | Arena-backed `split`/`lines` vectors keep `arena` separate from `data` so `realloc` never invalidates borrowed token views. |
| `core.c` | `ae_cell_*` (L2562–2588), `ae_shared_new` (L3695–3701), `ae_mutex_*` (L3705–3754), `ae_chan_*` (L3793+), `ae_pool_*` (L4022+) | C11 `_Atomic` (`memory_order_seq_cst`) for `ae_atomic`; OS mutex (`CreateMutexA` on Windows, `mtx_t` on POSIX) with `ae_guard_take` move-zeroing to prevent double-unlock; NULL checks trap via `ae_trap`. | Process-lifetime handles (`ae_atomic`, `ae_shared`, `ae_mutex`) are intentionally not freed until process exit. |

## 3. Checklist for Adding Any Future `unsafe` Site

Before introducing a new `unsafe {}` block, `unsafe fn`, or `extern "C"` declaration in `std/` or user code, verify every item below against `spec/unsafe.md`:

1. **Minimize scope**: Keep `unsafe {}` as small as possible; never mark a whole function `unsafe fn` when a safe wrapper around a narrow `unsafe {}` block suffices.
2. **Precondition documentation (`E0704`)**: Every `unsafe fn` must carry a `///` doc comment (enforced by `E0704`), and every `unsafe {}` block must carry a comment naming:
   - **Memory validity & extent**: pointers are non-null, live, and within the same allocation (`c_size_of[T]()`).
   - **Alignment**: address is a multiple of `c_align_of[T]()`.
   - **Initialization & aliasing**: slot is initialized before `deref()` and no overlapping tracked borrow is live.
   - **Thread context**: single-threaded assumptions or required synchronization (`Mutex`, `atomic` `seq_cst`).
3. **No silent `unsafe` (`W0702`)**: Confirm the compiler does not emit `W0702` (unnecessary `unsafe`).
4. **C-ABI boundary rules (`E0703`)**:
   - `extern "C"` signatures may only use scalars, `*const T` / `*mut T`, `#[repr(C)]` structs with >= 1 field, or borrowed arrays. Never pass owned `string`, `Vec`, `Map`, or enums across `extern "C"`.
   - Never mix `ae_std_alloc`/`ae_std_free` with `ae_std_alloc_aligned`/`ae_std_free_aligned`.
5. **No safe path to UB**: If a safe wrapper returns a raw pointer (e.g., `box_slot`, `rc_slot`), ensure reading/writing through it still requires `unsafe` at the call site.
6. **Verification**: Add deterministic tests and run legacy, `--pure`, and `--interp` modes (noting `extern "C"` symbols not in the interpreter are documented as compiled-backend-only) plus `scripts/parser_parity.py` and `scripts/pure_verify_report.py`.
