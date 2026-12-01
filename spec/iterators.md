# Iterators (S4.2 / B6)

Status: 1.0 surface as implemented 2026-12-02 (real trait model).

- `std/core/iter.ae` defines `pub trait Iterator { fn next(&mut self) -> Option[i64]; }`
  and `Range { current, end }`. `impl Iterator for Range` advances via
  `self.current` and returns the value it consumed; `next` takes an exclusive
  borrow, so calling it mutates the receiver. [R:iterators.trait-range]
- The inherent surface delegates to the same implementation:
  `next_value(&mut self)` returns `self.next()`, while `remaining(&self)`,
  `collect_remaining(&mut self)`, and the free functions
  `range_next`/`range_collect` keep their behavior. Mixing the trait name and
  the inherent name on one `Range` sees one cursor.
- `for x in it` where `it` has a concrete `impl Iterator` lowers to repeated
  `Iterator::next(&mut it)` calls: the loop binds the `Some` payload as
  `x: i64` and stops on `None`. A mutable bare variable is borrowed and
  advanced in place; any other shape (a `let` binding or a temporary) moves
  into a compiler-generated mutable slot. Both a concrete
  `impl Iterator for Range` and a user-defined struct implementing `Iterator`
  work through this path. [R:iterators.for-desugar]
- Compatibility: a struct with an inherent `next_value(&mut self) -> Option[i64]`
  but no `Iterator` impl keeps looping through that inherent method
  (`for_custom_iterator.ae`). When both exist, the trait `next` is the path
  the loop uses.
- Adapters over vectors are ordinary functions: `iter_map[T]`, `iter_filter[T]`,
  `iter_take[T]` for Copy elements, `iter_map_str`/`iter_filter_str` for
  `Vec[string]` element views, and the i64 convenience forms
  `vec_map`/`vec_filter`/`vec_take`. [R:iterators.adapters]
- The same path covers a `for x in it` over a borrowed iterator parameter
  (`fn drain[T: Iterator](it: &mut T)`), which dispatches through the
  instance's `impl Iterator`.
- Boundaries: there is no `dyn Iterator`/trait-object surface, and adapter
  chaining is 1.x work. The `for` forms over vectors, arrays, slices and token
  cursors are unchanged. [R:iterators.no-dyn]
