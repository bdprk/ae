# Iterators (S4.2 / B6)

Status: 1.0 surface as implemented 2026-12-01.

- `std/core/iter.ae` defines the `Iterator` trait (`next(it: T) -> Option[i64]`)
  and the `Range { current, end }` struct.
- The trait's `next` takes its receiver by value, so it reports the current
  value; advancing iteration uses the inherent surface:
  `next_value(&mut self)`, `remaining(&self)` and
  `collect_remaining(&mut self) -> Vec[i64]`, plus `range_next`/`range_collect`. [R:iterators.trait-range]
- `for x in range_var` desugars through `Range::next_value`: the loop binds the
  `Some` payload as `x: i64` and stops on `None`. A mutable bare `Range` is
  borrowed in place; a non-variable value moves into a hidden mutable slot. [R:iterators.for-desugar]
- Adapters over vectors are ordinary functions: `iter_map[T]`, `iter_filter[T]`,
  `iter_take[T]` for Copy elements, `iter_map_str`/`iter_filter_str` for
  `Vec[string]` element views, and the i64 convenience forms
  `vec_map`/`vec_filter`/`vec_take`. [R:iterators.adapters]
- A generic `dyn Iterator`/trait-object surface and desugaring of arbitrary
  user-defined iterator structs remain 1.x work; the `for` forms over vectors,
  arrays, slices and token cursors are unchanged. [R:iterators.no-dyn]
