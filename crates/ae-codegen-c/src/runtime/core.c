typedef struct { const char *ptr; int64_t len; int64_t cap; bool owned; } ae_str;

// Integer math builtins (min/max/abs) on i64, distinct from the f64
// MathCall surface: `abs` reports overflow on INT64_MIN, `min`/`max` are
// branch-free comparisons.
static int64_t ae_int_abs(int64_t value, size_t line, size_t column) {
    if (value == INT64_MIN) ae_fail_at("integer overflow", line, column);
    return value < 0 ? -value : value;
}
static inline int64_t ae_int_min(int64_t a, int64_t b) {
    return a < b ? a : b;
}
static inline int64_t ae_int_max(int64_t a, int64_t b) {
    return a > b ? a : b;
}

// `AE_ALLOC_LIMIT` caps the cumulative bytes the runtime hands out, which is
// how the test suite reaches the out-of-memory path on purpose. It is a
// diagnostic, not a policy knob: the default is unlimited. The read is lazy and
// guarded by an exchange so concurrent first allocations cannot race getenv.
// unit: ae_alloc_try
static _Atomic uint64_t ae_alloc_budget_g = UINT64_MAX;
static _Atomic uint64_t ae_alloc_total_g = 0;
static _Atomic int ae_alloc_ready_g = 0;
static void ae_alloc_env(void) {
    const char *limit = getenv("AE_ALLOC_LIMIT");
    if (!limit || !*limit) return;
    char *end = NULL;
    unsigned long long value = strtoull(limit, &end, 10);
    if (end == limit || *end) return;
    atomic_store(&ae_alloc_budget_g, (uint64_t)value);
}
// unit: -
static inline void *ae_alloc_try(size_t size) {
    if (atomic_load_explicit(&ae_alloc_ready_g, memory_order_acquire) != 2) {
        int expected = 0;
        if (atomic_compare_exchange_strong(&ae_alloc_ready_g, &expected, 1)) {
            ae_alloc_env();
            atomic_store_explicit(&ae_alloc_ready_g, 2, memory_order_release);
        } else {
            while (atomic_load_explicit(&ae_alloc_ready_g, memory_order_acquire) != 2) {}
        }
    }
    const uint64_t budget = atomic_load_explicit(&ae_alloc_budget_g, memory_order_relaxed);
    if (budget == UINT64_MAX) {
        return malloc(size);
    }
    if ((uint64_t)size > budget) return NULL;
    uint64_t previous = atomic_fetch_add(&ae_alloc_total_g, (uint64_t)size);
    if (previous > budget - (uint64_t)size) {
        atomic_fetch_sub(&ae_alloc_total_g, (uint64_t)size);
        return NULL;
    }
    void *block = malloc(size);
    if (!block) atomic_fetch_sub(&ae_alloc_total_g, (uint64_t)size);
    return block;
}
static inline char *ae_str_alloc(int64_t len) {
    char *out = (char *)ae_alloc_try((size_t)len + 1u);
    if (!out) ae_trap("out of memory");
    return out;
}
static inline ae_str ae_str_from_parts_cap(const char *ptr, int64_t len, int64_t cap, bool owned) {
    ae_str value = { ptr, len, cap, owned };
    return value;
}
static inline ae_str ae_str_from_parts(const char *ptr, int64_t len, bool owned) {
    ae_str value = { ptr, len, owned ? len : 0, owned };
    return value;
}
static inline void ae_str_release(ae_str *slot) {
    if (slot->owned && slot->ptr) free((void *)slot->ptr);
    slot->ptr = NULL;
    slot->len = 0;
    slot->cap = 0;
    slot->owned = false;
}
// Move a value out of a slot without releasing it: the destination owns the
// buffer, and the (conservative) release of the moved-from slot sees empty.
static inline ae_str ae_str_take(ae_str *slot) {
    ae_str value = *slot;
    slot->ptr = NULL;
    slot->len = 0;
    slot->cap = 0;
    slot->owned = false;
    return value;
}
// Borrowed face of a string: shares the bytes, never releases them. Used for
// field/element reads and `slice_view`, where the owner stays responsible.
static inline ae_str ae_str_view(ae_str value) {
    value.cap = 0;
    value.owned = false;
    return value;
}
static inline bool ae_str_eq(ae_str a, ae_str b) {
    if (a.len != b.len) return false;
    if (a.len <= 8) {
        for (int64_t i = 0; i < a.len; i++) {
            if (a.ptr[i] != b.ptr[i]) return false;
        }
        return true;
    }
    return memcmp(a.ptr, b.ptr, (size_t)a.len) == 0;
}
static inline ae_str ae_str_alloc_copy(const char *ptr, int64_t len) {
    char *out = ae_str_alloc(len);
    if (len > 0) memcpy(out, ptr, (size_t)len);
    out[len] = 0;
    return ae_str_from_parts(out, len, true);
}
static inline ae_str ae_str_clone(ae_str value) {
    return ae_str_alloc_copy(value.ptr, value.len);
}
// Concatenation consumes both operands, like the main runtime: an owned
// operand is released after its bytes are copied, a view or literal is only
// read. Callers hand over owned values (taken from their slot) or clones, so
// every input is either disposable or untouched-by-ownership.
// The positioned form names the concat's allocation site, so an exhausted
// AE_ALLOC_LIMIT reports the expression instead of ae:0:0 (ADR-0240).
static inline ae_str ae_str_concat_at(ae_str a, ae_str b, size_t line, size_t column) {
    if (a.len < 0 || b.len < 0 || a.len > INT64_MAX - b.len) ae_fail_at("string too long", line, column);
    if (b.len == 0) {
        ae_str_release(&b);
        // Appending an empty string is the view-to-owned conversion used by
        // `to_string`/`slice(s, 0, len(s))`. A borrowed `a` (a literal, a
        // field/element view, `slice_view`) must become an owned copy, or the
        // result would dangle once its owner is released.
        if (!a.owned && a.len > 0) return ae_str_clone(a);
        return a;
    }
    const int64_t total = a.len + b.len;
    // Fast path: `a` is an owned buffer with spare capacity — append in place in O(b.len).
    if (a.owned && a.ptr && total <= a.cap) {
        memmove((char *)a.ptr + a.len, b.ptr, (size_t)b.len);
        ((char *)a.ptr)[total] = 0;
        a.len = total;
        ae_str_release(&b);
        return a;
    }
    // Amortized O(1) growth when AE_ALLOC_LIMIT is not active.
    const bool ready = atomic_load_explicit(&ae_alloc_ready_g, memory_order_acquire) == 2;
    const bool unlimited = ready && atomic_load_explicit(&ae_alloc_budget_g, memory_order_relaxed) == UINT64_MAX;
    if (unlimited && a.owned && a.ptr) {
        const bool overlaps = b.ptr
            && (uintptr_t)b.ptr >= (uintptr_t)a.ptr
            && (uintptr_t)b.ptr < (uintptr_t)a.ptr + (size_t)a.len;
        int64_t new_cap = a.cap > 16 ? a.cap : 16;
        while (new_cap < total) {
            if (new_cap > INT64_MAX / 2) { new_cap = total; break; }
            new_cap *= 2;
        }
        if (!overlaps) {
            char *out = (char *)realloc((void *)a.ptr, (size_t)new_cap + 1u);
            if (!out) ae_fail_at("out of memory", line, column);
            memcpy(out + a.len, b.ptr, (size_t)b.len);
            out[total] = 0;
            ae_str_release(&b);
            return ae_str_from_parts_cap(out, total, new_cap, true);
        }
    }
    char *out = (char *)ae_alloc_try((size_t)total + 1u);
    if (!out) ae_fail_at("out of memory", line, column);
    if (a.len > 0) memcpy(out, a.ptr, (size_t)a.len);
    if (b.len > 0) memcpy(out + a.len, b.ptr, (size_t)b.len);
    out[total] = 0;
    ae_str_release(&a);
    ae_str_release(&b);
    return ae_str_from_parts_cap(out, total, total, true);
}
static inline ae_str ae_str_concat(ae_str a, ae_str b) {
    return ae_str_concat_at(a, b, 0, 0);
}
static inline int64_t ae_str_len(ae_str value) { return value.len; }
static inline void ae_print_str(ae_str value) {
    if (value.len > 0) fwrite(value.ptr, 1, (size_t)value.len, stdout);
    fputc(10, stdout);
}
static inline int64_t ae_write_stdout_value(ae_str value) {
    int64_t written = 0;
    if (value.len > 0) written = (int64_t)fwrite(value.ptr, 1, (size_t)value.len, stdout);
    fflush(stdout);
    return written;
}
static inline int64_t ae_write_stderr_value(ae_str value) {
    int64_t written = 0;
    if (value.len > 0) written = (int64_t)fwrite(value.ptr, 1, (size_t)value.len, stderr);
    fflush(stderr);
    return written;
}
static inline bool ae_utf8_continue_byte(unsigned char byte) { return (byte & 0xC0) == 0x80; }
// Same rule as the main runtime: len/slice count bytes, but a slice may not
// end in the middle of a character. Malformed input bytes are left alone.
static inline void ae_str_check_bounds(ae_str value, int64_t start, int64_t end, size_t line, size_t column) {
    if (start < 0 || end < start || end > value.len) ae_fail_at("string index out of bounds", line, column);
    if ((start > 0 && start < value.len && ae_utf8_continue_byte((unsigned char)value.ptr[start]))
        || (end > 0 && end < value.len && ae_utf8_continue_byte((unsigned char)value.ptr[end]))) {
        ae_fail_at("string index splits a UTF-8 character", line, column);
    }
}
static inline ae_str ae_str_slice_view(ae_str value, int64_t start, int64_t end, size_t line, size_t column) {
    ae_str_check_bounds(value, start, end, line, column);
    return ae_str_from_parts(value.ptr + start, end - start, false);
}
static inline ae_str ae_str_slice(ae_str value, int64_t start, int64_t end, size_t line, size_t column) {
    ae_str_check_bounds(value, start, end, line, column);
    return ae_str_alloc_copy(value.ptr + start, end - start);
}
static inline size_t ae_u64_to_buf(uint64_t value, char out[24]) {
    char tmp[24];
    size_t n = 0;
    do {
        tmp[n++] = (char)('0' + (value % 10u));
        value /= 10u;
    } while (value != 0);
    for (size_t i = 0; i < n; i++) out[i] = tmp[n - 1 - i];
    return n;
}
static inline size_t ae_i64_to_buf(int64_t value, char out[24]) {
    if (value >= 0) return ae_u64_to_buf((uint64_t)value, out);
    out[0] = '-';
    const uint64_t mag = (uint64_t)(-(value + 1)) + 1u;
    return 1u + ae_u64_to_buf(mag, out + 1);
}
static inline ae_str ae_str_from_i64(int64_t value) {
    char buffer[24];
    const size_t length = ae_i64_to_buf(value, buffer);
    return ae_str_alloc_copy(buffer, (int64_t)length);
}
static inline ae_str ae_str_from_u64(uint64_t value) {
    char buffer[24];
    const size_t length = ae_u64_to_buf(value, buffer);
    return ae_str_alloc_copy(buffer, (int64_t)length);
}
static inline ae_str ae_str_from_char(uint32_t value) {
    char buffer[4];
    const size_t length = ae_utf8_encode(value, buffer);
    return ae_str_alloc_copy(buffer, (int64_t)length);
}
static inline ae_str ae_str_from_bool(int64_t value) {
    return value ? ae_str_alloc_copy("true", 4) : ae_str_alloc_copy("false", 5);
}
static inline ae_str ae_str_from_f64(double value) {
    char buffer[96];
    const size_t length = ae_f64_text(value, buffer, sizeof buffer);
    return ae_str_alloc_copy(buffer, (int64_t)length);
}

// Generic vectors (ADR-0238 stage 2): element bytes plus, for owned element
// kinds, the thunk that releases one element in place. Copy elements pass
// NULL and the vector only moves bytes and frees its buffer. Pop, overwrite
// and scope release run each element's own release exactly once.
typedef struct {
    void *data;
    int64_t len;
    int64_t cap;
    int64_t elem_size;
    void (*drop)(void *);
    void *arena;
} ae_vec;
// Arena-backed vectors (split/lines, ADR-49): borrowed string elements point
// into `arena`, released together with `data`. N tokens then cost two
// allocations instead of N, with no per-element drop. NULL for every other
// vector. The arena is separate from `data`, so a later push/realloc of the
// element array never invalidates the borrowed token views.
static inline ae_vec ae_vec_new(int64_t elem_size, void (*drop)(void *)) {
    ae_vec value;
    value.data = NULL;
    value.len = 0;
    value.cap = 0;
    value.elem_size = elem_size > 0 ? elem_size : 1;
    value.drop = drop;
    value.arena = NULL;
    return value;
}
static inline void ae_vec_reserve(ae_vec *v, int64_t want) {
    if (want <= v->cap) return;
    int64_t cap = v->cap > 0 ? v->cap : 4;
    while (cap < want) {
        if (cap > INT64_MAX / 2) ae_trap("vector too large");
        cap *= 2;
    }
    if ((size_t)cap > SIZE_MAX / (size_t)v->elem_size) ae_trap("vector too large");
    void *data = realloc(v->data, (size_t)cap * (size_t)v->elem_size);
    if (!data) ae_trap("out of memory");
    v->data = data;
    v->cap = cap;
}
static inline void *ae_vec_at(ae_vec *v, int64_t index, size_t line, size_t column) {
    if (index < 0 || index >= v->len) ae_fail_at("array index out of bounds", line, column);
    return (char *)v->data + (size_t)index * (size_t)v->elem_size;
}
// A fixed array's length is part of its type, so a constant index the frontend
// can prove in range elides this check (M2.10); every other index goes through
// it and traps at the access site (ADR-0240).
static inline size_t ae_array_index(int64_t index, size_t len, size_t line, size_t column) {
    if (index < 0 || (uint64_t)index >= (uint64_t)len) ae_fail_at("array index out of bounds", line, column);
    return (size_t)index;
}
static inline void ae_vec_push(ae_vec *v, const void *elem) {
    ae_vec_reserve(v, v->len + 1);
    memcpy((char *)v->data + (size_t)v->len * (size_t)v->elem_size, elem, (size_t)v->elem_size);
    v->len += 1;
}
static inline void ae_vec_store(ae_vec *v, int64_t index, const void *elem, size_t line, size_t column) {
    void *slot = ae_vec_at(v, index, line, column);
    if (v->drop) v->drop(slot);
    memcpy(slot, elem, (size_t)v->elem_size);
}
// `swap(v, i, j)`: bounds-check both indices, then exchange the element
// bytes. Valid for every element kind; a string or owned struct travels with
// its bytes, so both slots remain valid and nothing is released.
static inline void ae_vec_swap(ae_vec *v, int64_t first, int64_t second, size_t line, size_t column) {
    char *a = (char *)ae_vec_at(v, first, line, column);
    char *b = (char *)ae_vec_at(v, second, line, column);
    if (a == b) return;
    for (size_t at = 0; at < (size_t)v->elem_size; at++) {
        const char temporary = a[at];
        a[at] = b[at];
        b[at] = temporary;
    }
}
// `insert(v, i, x)`: open a slot at `i` (0..=len) and move the new element's
// bytes in; growth goes through the same reserve helper as push.
static inline void ae_vec_insert(ae_vec *v, int64_t index, const void *elem, size_t line, size_t column) {
    if (index < 0 || index > v->len) ae_fail_at("vector insert index out of bounds", line, column);
    ae_vec_reserve(v, v->len + 1);
    char *base = (char *)v->data;
    if (index < v->len) {
        memmove(base + (size_t)(index + 1) * (size_t)v->elem_size,
                base + (size_t)index * (size_t)v->elem_size,
                (size_t)(v->len - index) * (size_t)v->elem_size);
    }
    memcpy(base + (size_t)index * (size_t)v->elem_size, elem, (size_t)v->elem_size);
    v->len += 1;
}
// `remove_at(v, i)`: release the element's own state once, then close the
// hole; the tail shift copies bytes and the stale tail is beyond the length,
// so nothing is released twice.
static inline void ae_vec_remove_at(ae_vec *v, int64_t index, size_t line, size_t column) {
    void *slot = ae_vec_at(v, index, line, column);
    if (v->drop) v->drop(slot);
    if (index + 1 < v->len) {
        memmove((char *)v->data + (size_t)index * (size_t)v->elem_size,
                (char *)v->data + (size_t)(index + 1) * (size_t)v->elem_size,
                (size_t)(v->len - index - 1) * (size_t)v->elem_size);
    }
    v->len -= 1;
}
// A store's slot is resolved before the value is evaluated: `v[i] = <expr>`
// must report an out-of-bounds index even when the value itself would trap.
static inline int64_t ae_vec_check(ae_vec *v, int64_t index, size_t line, size_t column) {
    ae_vec_at(v, index, line, column);
    return index;
}
static inline void ae_vec_pop(ae_vec *v, size_t line, size_t column) {
    if (v->len == 0) ae_fail_at("pop from empty vector", line, column);
    v->len -= 1;
    if (v->drop) v->drop((char *)v->data + (size_t)v->len * (size_t)v->elem_size);
}
static inline void ae_vec_release(ae_vec *v) {
    if (v->drop) {
        for (int64_t i = 0; i < v->len; i++) {
            v->drop((char *)v->data + (size_t)i * (size_t)v->elem_size);
        }
    }
    free(v->data);
    free(v->arena);
    v->data = NULL;
    v->arena = NULL;
    v->len = 0;
    v->cap = 0;
}
static inline ae_vec ae_vec_take(ae_vec *v) {
    ae_vec value = *v;
    v->data = NULL;
    v->arena = NULL;
    v->len = 0;
    v->cap = 0;
    v->drop = NULL;
    return value;
}
// ADR-0250 vector rung: move one string element out. An element that is a
// borrowed view into the vector's arena cannot leave (the vector frees the
// arena), so its bytes are copied into a fresh owned buffer; an owned slot
// transfers directly. The source slot is cleared either way, so the vector's
// release skips it.
static inline void ae_vec_take_str(ae_vec *v, int64_t index, ae_str *out, size_t line, size_t column) {
    ae_str *slot = (ae_str *)ae_vec_at(v, index, line, column);
    if (slot->owned) {
        *out = ae_str_take(slot);
    } else {
        *out = ae_str_alloc_copy(slot->ptr, slot->len);
        slot->ptr = NULL;
        slot->len = 0;
        slot->owned = false;
    }
}
// Move one non-string owned element as bytes: the destination takes the
// value, the source slot is zeroed (the vector's drop hook then skips it).
static inline void ae_vec_take_elem(ae_vec *v, int64_t index, void *out, size_t size, size_t line, size_t column) {
    void *slot = ae_vec_at(v, index, line, column);
    if (size != (size_t)v->elem_size) ae_fail_at("internal: vector element size mismatch", line, column);
    memcpy(out, slot, size);
    memset(slot, 0, size);
}
static inline int64_t ae_vec_len(const ae_vec *v) { return v->len; }
static inline void ae_str_release_elem(void *p) { ae_str_release((ae_str *)p); }
static inline void ae_vec_release_elem(void *p) { ae_vec_release((ae_vec *)p); }
static inline void ae_vec_copy_copy(void *dst, const void *src) {
    const ae_vec *from = (const ae_vec *)src;
    ae_vec *to = (ae_vec *)dst;
    *to = ae_vec_new(from->elem_size, from->drop);
    for (int64_t i = 0; i < from->len; i++) {
        ae_vec_push(to, (char *)from->data + (size_t)i * (size_t)from->elem_size);
    }
}
static inline void ae_vec_copy_str(void *dst, const void *src) {
    const ae_vec *from = (const ae_vec *)src;
    ae_vec *to = (ae_vec *)dst;
    *to = ae_vec_new(from->elem_size, from->drop);
    for (int64_t i = 0; i < from->len; i++) {
        ae_str cloned = ae_str_clone(*(const ae_str *)((const char *)from->data + (size_t)i * (size_t)from->elem_size));
        ae_vec_push(to, &cloned);
    }
}
static inline void ae_vec_copy_vecs(void *dst, const void *src) {
    const ae_vec *from = (const ae_vec *)src;
    ae_vec *to = (ae_vec *)dst;
    *to = ae_vec_new(from->elem_size, from->drop);
    for (int64_t i = 0; i < from->len; i++) {
        ae_vec cloned;
        ae_vec_copy_copy(&cloned, (const char *)from->data + (size_t)i * (size_t)from->elem_size);
        ae_vec_push(to, &cloned);
    }
}
static inline void ae_vec_copy_strvecs(void *dst, const void *src) {
    const ae_vec *from = (const ae_vec *)src;
    ae_vec *to = (ae_vec *)dst;
    *to = ae_vec_new(from->elem_size, from->drop);
    for (int64_t i = 0; i < from->len; i++) {
        ae_vec cloned;
        ae_vec_copy_str(&cloned, (const char *)from->data + (size_t)i * (size_t)from->elem_size);
        ae_vec_push(to, &cloned);
    }
}
// `bytes(s)`: one i64 element per byte, so the values print as numbers.
static inline ae_vec ae_vec_bytes(ae_str s) {
    ae_vec v = ae_vec_new((int64_t)sizeof(int64_t), NULL);
    ae_vec_reserve(&v, s.len);
    for (int64_t i = 0; i < s.len; i++) {
        int64_t byte = (int64_t)(unsigned char)s.ptr[i];
        ae_vec_push(&v, &byte);
    }
    return v;
}

// Slices (ADR-0236): a read-only fat pointer over a vector, an array, or
// another slice. The element storage stays with the source; a slice is never
// released. `ae_slice` also carries mutable windows: the same header, with
// writes bounds-checked at the access site.
typedef struct {
    void *data;
    int64_t len;
    int64_t elem_size;
} ae_slice;

static inline ae_slice ae_slice_view(void *data, int64_t len, int64_t elem_size) {
    ae_slice value;
    value.data = data;
    value.len = len;
    value.elem_size = elem_size > 0 ? elem_size : 1;
    return value;
}
static inline int64_t ae_slice_len(ae_slice s) { return s.len; }
static inline void *ae_slice_at(ae_slice s, int64_t index, size_t line, size_t column) {
    if (index < 0 || index >= s.len) ae_fail_at("array index out of bounds", line, column);
    return (char *)s.data + (size_t)index * (size_t)s.elem_size;
}
static inline void *ae_slice_at_mut(ae_slice *s, int64_t index, size_t line, size_t column) {
    if (index < 0 || index >= s->len) ae_fail_at("array index out of bounds", line, column);
    return (char *)s->data + (size_t)index * (size_t)s->elem_size;
}
static inline ae_slice ae_slice_range(ae_slice s, int64_t start, int64_t end, size_t line, size_t column) {
    if (start < 0 || end < start || end > s.len) ae_fail_at("slice range out of bounds", line, column);
    // A full window is the slice itself; this also keeps an empty slice's
    // NULL data out of pointer arithmetic (ADR-0236).
    if (start == 0 && end == s.len) return s;
    return ae_slice_view(
        (char *)s.data + (size_t)start * (size_t)s.elem_size,
        end - start,
        s.elem_size
    );
}

// ---- Vector ordering and string joins -------------------------------------
// Only the element kinds the accepted corpus sorts get a comparator; a
// vector of another element kind still fails closed in the emitter.
static inline int ae_vec_cmp_i64(const void *a, const void *b) {
    const int64_t x = *(const int64_t *)a;
    const int64_t y = *(const int64_t *)b;
    return (x > y) - (x < y);
}
static inline int ae_vec_cmp_f64(const void *a, const void *b) {
    const double x = *(const double *)a;
    const double y = *(const double *)b;
    const int x_nan = isnan(x);
    const int y_nan = isnan(y);
    // Total order: NaN sorts after every number (two NaNs equal), -0.0 before +0.0.
    if (x_nan || y_nan) {
        if (x_nan && y_nan) return 0;
        return x_nan ? 1 : -1;
    }
    if (x < y) return -1;
    if (x > y) return 1;
    if (x == 0.0 && y == 0.0) {
        const int x_neg = signbit(x) != 0;
        const int y_neg = signbit(y) != 0;
        return x_neg == y_neg ? 0 : (x_neg ? -1 : 1);
    }
    return 0;
}
static inline int ae_vec_cmp_str(const void *a, const void *b) {
    const ae_str x = *(const ae_str *)a;
    const ae_str y = *(const ae_str *)b;
    const int64_t common = x.len < y.len ? x.len : y.len;
    const int order = common > 0 ? memcmp(x.ptr, y.ptr, (size_t)common) : 0;
    if (order != 0) return order;
    return (x.len > y.len) - (x.len < y.len);
}
// qsort's comparator is an indirect call per comparison, which dominates a
// large i64 sort; this quicksort (median of three, insertion sort below
// sixteen elements, the larger partition looped) keeps comparisons inline.
// Recursion is on the smaller partition only, so depth is bounded by
// log2(len). Equal keys are interchangeable, which is all `sort` promises.
static inline void ae_sort_i64_between(int64_t *a, int64_t lo, int64_t hi) {
    while (hi - lo > 15) {
        const int64_t mid = lo + (hi - lo) / 2;
        if (a[mid] < a[lo]) { const int64_t t = a[mid]; a[mid] = a[lo]; a[lo] = t; }
        if (a[hi] < a[lo]) { const int64_t t = a[hi]; a[hi] = a[lo]; a[lo] = t; }
        if (a[hi] < a[mid]) { const int64_t t = a[hi]; a[hi] = a[mid]; a[mid] = t; }
        const int64_t pivot = a[mid];
        int64_t i = lo;
        int64_t j = hi;
        while (i <= j) {
            while (a[i] < pivot) i++;
            while (a[j] > pivot) j--;
            if (i <= j) {
                const int64_t t = a[i];
                a[i] = a[j];
                a[j] = t;
                i++;
                j--;
            }
        }
        if (j - lo < hi - i) {
            ae_sort_i64_between(a, lo, j);
            lo = i;
        } else {
            ae_sort_i64_between(a, i, hi);
            hi = j;
        }
    }
    for (int64_t i = lo + 1; i <= hi; i++) {
        const int64_t value = a[i];
        int64_t j = i - 1;
        while (j >= lo && a[j] > value) {
            a[j + 1] = a[j];
            j--;
        }
        a[j + 1] = value;
    }
}
static inline void ae_vec_sort_i64(ae_vec *v) {
    if (v->len > 1 && v->elem_size == (int64_t)sizeof(int64_t)) {
        ae_sort_i64_between((int64_t *)v->data, 0, v->len - 1);
    } else if (v->len > 1) {
        qsort(v->data, (size_t)v->len, (size_t)v->elem_size, ae_vec_cmp_i64);
    }
}
static inline void ae_vec_sort_f64(ae_vec *v) { qsort(v->data, (size_t)v->len, (size_t)v->elem_size, ae_vec_cmp_f64); }
static inline void ae_vec_sort_str(ae_vec *v) { qsort(v->data, (size_t)v->len, (size_t)v->elem_size, ae_vec_cmp_str); }
static inline void ae_vec_reverse(ae_vec *v) {
    if (v->len < 2) return;
    char *tmp = (char *)malloc((size_t)v->elem_size);
    if (!tmp) ae_trap("out of memory");
    for (int64_t i = 0; i < v->len / 2; i++) {
        char *a = (char *)v->data + (size_t)i * (size_t)v->elem_size;
        char *b = (char *)v->data + (size_t)(v->len - 1 - i) * (size_t)v->elem_size;
        memcpy(tmp, a, (size_t)v->elem_size);
        memcpy(a, b, (size_t)v->elem_size);
        memcpy(b, tmp, (size_t)v->elem_size);
    }
    free(tmp);
}
static inline ae_str ae_vec_join(const ae_vec *v, ae_str sep) {
    if (v->len == 0) return ae_str_alloc_copy("", 0);
    if (sep.len != 0 && v->len - 1 > INT64_MAX / sep.len) ae_trap("string too long");
    int64_t total = sep.len * (v->len - 1);
    const ae_str *items = (const ae_str *)v->data;
    for (int64_t i = 0; i < v->len; i++) {
        if (total > INT64_MAX - items[i].len) ae_trap("string too long");
        total += items[i].len;
    }
    char *out = ae_str_alloc(total);
    int64_t at = 0;
    for (int64_t i = 0; i < v->len; i++) {
        if (i > 0) {
            if (sep.len > 0) memcpy(out + at, sep.ptr, (size_t)sep.len);
            at += sep.len;
        }
        if (items[i].len > 0) memcpy(out + at, items[i].ptr, (size_t)items[i].len);
        at += items[i].len;
    }
    out[at] = 0;
    return ae_str_from_parts(out, total, true);
}
// count_lines_with(text, pattern): newline-delimited lines containing the
// pattern. Single pass, no allocations.
static inline int ae_line_contains(ae_str line, ae_str pattern) {
    if (pattern.len == 0) return 1;
    if (pattern.len > line.len) return 0;
    const char first = pattern.ptr[0];
    int64_t i = 0;
    while (i + pattern.len <= line.len) {
        const char *hit = memchr(line.ptr + i, first, (size_t)(line.len - i - pattern.len + 1));
        if (!hit) return 0;
        i = (int64_t)(hit - line.ptr);
        if (memcmp(line.ptr + i, pattern.ptr, (size_t)pattern.len) == 0) return 1;
        i += 1;
    }
    return 0;
}
static inline int64_t ae_count_lines_with(ae_str text, ae_str pattern) {
    if (text.len == 0) return 0;
    int64_t count = 0;
    const char *p = text.ptr;
    int64_t remain = text.len;
    while (remain > 0) {
        const char *nl = (const char *)memchr(p, 0x0a, (size_t)remain);
        const int64_t line_len = nl ? (int64_t)(nl - p) : remain;
        if (ae_line_contains(ae_str_from_parts(p, line_len, false), pattern)) count += 1;
        if (!nl) break;
        remain -= line_len + 1;
        p += line_len + 1;
    }
    return count;
}
static inline bool ae_str_starts_with(ae_str s, ae_str prefix) {
    return prefix.len <= s.len && (prefix.len == 0 || memcmp(s.ptr, prefix.ptr, (size_t)prefix.len) == 0);
}
static inline bool ae_str_ends_with(ae_str s, ae_str suffix) {
    return suffix.len <= s.len
        && (suffix.len == 0 || memcmp(s.ptr + (s.len - suffix.len), suffix.ptr, (size_t)suffix.len) == 0);
}
static inline bool ae_str_contains(ae_str haystack, ae_str needle) {
    if (needle.len == 0) return true;
    if (haystack.len < needle.len) return false;
    return strstr(haystack.ptr, needle.ptr) != NULL;
}
static inline int64_t ae_str_find(ae_str haystack, ae_str needle) {
    if (needle.len == 0) return 0;
    if (needle.len > haystack.len) return -1;
    if (needle.len == 1) {
        const char *hit = (const char *)memchr(haystack.ptr, needle.ptr[0], (size_t)haystack.len);
        return hit == NULL ? -1 : (int64_t)(hit - haystack.ptr);
    }
    const char first = needle.ptr[0];
    for (int64_t i = 0; i + needle.len <= haystack.len; ) {
        const char *hit = (const char *)memchr(
            haystack.ptr + i,
            first,
            (size_t)(haystack.len - needle.len - i + 1)
        );
        if (!hit) return -1;
        i = (int64_t)(hit - haystack.ptr);
        if (memcmp(haystack.ptr + i, needle.ptr, (size_t)needle.len) == 0) return i;
        i += 1;
    }
    return -1;
}

// String splitting, line splitting and UTF-8 helpers. Each token is its own
// owned string (the pure backend's vector stores ae_str elements), so the
// result vector releases them through its element thunk.
static inline int64_t ae_find_sep(const char *base, int64_t from, int64_t len, ae_str sep) {
    if (from >= len || sep.len > len - from) return -1;
    if (sep.len == 1) {
        const char *hit = (const char *)memchr(base + from, sep.ptr[0], (size_t)(len - from));
        return hit == NULL ? -1 : (int64_t)(hit - base);
    }
    const char first = sep.ptr[0];
    for (int64_t i = from; i + sep.len <= len; ) {
        const char *hit = (const char *)memchr(base + i, first, (size_t)(len - sep.len - i + 1));
        if (!hit) return -1;
        i = (int64_t)(hit - base);
        if (memcmp(hit, sep.ptr, (size_t)sep.len) == 0) return i;
        i += 1;
    }
    return -1;
}
static inline ae_vec ae_vec_split(ae_str s, ae_str sep, size_t line, size_t column) {
    if (sep.len == 0) ae_fail_at("empty separator", line, column);
    // Two passes (ADR-49): count tokens, then allocate the element array and
    // ONE shared byte arena at exact size. Every token is a borrowed view into
    // the arena, so N tokens cost two allocations and no per-token malloc/free.
    int64_t count = 1;
    if (sep.len == 1) {
        // Hot path (one-byte separator, e.g. split(text, " ")): the arena size
        // `s.len + 1` does not depend on the token count — each separator byte
        // becomes the terminator its token needs — so one copy of the whole
        // string plus in-place NUL writes replaces both the per-token copy and
        // the per-token search of the general path below.
        const char needle = sep.ptr[0];
        for (int64_t i = 0; i < s.len; i++) count += (s.ptr[i] == needle);
        if (count > INT64_MAX / (int64_t)sizeof(ae_str)) ae_fail_at("vector too large", line, column);
        ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), NULL);
        out.data = ae_alloc_try((size_t)count * sizeof(ae_str));
        if (!out.data) ae_trap("out of memory");
        out.arena = ae_alloc_try((size_t)s.len + 1u);
        if (!out.arena) ae_trap("out of memory");
        out.len = count;
        out.cap = count;
        char *arena = (char *)out.arena;
        if (s.len > 0) memcpy(arena, s.ptr, (size_t)s.len);
        arena[s.len] = 0;
        ae_str *slots = (ae_str *)out.data;
        int64_t start = 0;
        int64_t index = 0;
        for (int64_t i = 0; i < s.len; i++) {
            if (arena[i] != needle) continue;
            arena[i] = 0;
            slots[index] = ae_str_from_parts(arena + start, i - start, false);
            index += 1;
            start = i + 1;
        }
        slots[index] = ae_str_from_parts(arena + start, s.len - start, false);
        return out;
    }
    for (int64_t at = ae_find_sep(s.ptr, 0, s.len, sep); at >= 0;
         at = ae_find_sep(s.ptr, at + sep.len, s.len, sep)) {
        count += 1;
    }
    if (count > INT64_MAX / (int64_t)sizeof(ae_str)) ae_fail_at("vector too large", line, column);
    int64_t bytes = (s.len - (count - 1) * sep.len) + count;
    ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), NULL);
    out.data = ae_alloc_try((size_t)count * sizeof(ae_str));
    if (!out.data) ae_trap("out of memory");
    out.arena = ae_alloc_try((size_t)bytes);
    if (!out.arena) ae_trap("out of memory");
    out.len = count;
    out.cap = count;
    char *cursor = (char *)out.arena;
    ae_str *slots = (ae_str *)out.data;
    int64_t start = 0;
    int64_t index = 0;
    for (int64_t at = ae_find_sep(s.ptr, 0, s.len, sep); at >= 0;
         at = ae_find_sep(s.ptr, at + sep.len, s.len, sep)) {
        int64_t n = at - start;
        if (n > 0) memcpy(cursor, s.ptr + start, (size_t)n);
        cursor[n] = 0;
        slots[index] = ae_str_from_parts(cursor, n, false);
        index += 1;
        cursor += n + 1;
        start = at + sep.len;
    }
    int64_t n = s.len - start;
    if (n > 0) memcpy(cursor, s.ptr + start, (size_t)n);
    cursor[n] = 0;
    slots[index] = ae_str_from_parts(cursor, n, false);
    return out;
}
static inline ae_vec ae_vec_lines(ae_str s) {
    // Two passes (ADR-49): count lines and the bytes they carry, then
    // allocate the element array and ONE shared byte arena. The second pass
    // is one copy plus in-place NUL writes, with borrowed views per line.
    // A line break is `\n` or `\r\n`: the `\r` before the newline is not part
    // of the line, so a text file read on Windows yields the same lines as on
    // Linux (Rust's `str::lines` and Go's `bufio.Scanner` do the same).
    int64_t count = 0;
    int64_t bytes = 0;
    int64_t start = 0;
    while (start < s.len) {
        const char *nl = (const char *)memchr(s.ptr + start, '\n', (size_t)(s.len - start));
        const int64_t end = nl ? (int64_t)(nl - s.ptr) : s.len;
        count += 1;
        bytes += (end - start) + 1;
        if (!nl) break;
        start = end + 1;
    }
    ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), NULL);
    if (count == 0) return out;
    out.data = ae_alloc_try((size_t)count * sizeof(ae_str));
    if (!out.data) ae_trap("out of memory");
    out.arena = ae_alloc_try((size_t)bytes);
    if (!out.arena) ae_trap("out of memory");
    out.len = count;
    out.cap = count;
    char *arena = (char *)out.arena;
    ae_str *slots = (ae_str *)out.data;
    // One copy of the text plus in-place NUL writes: the arena already has a
    // byte for every line's terminator (a newline's own byte, or the single
    // spare byte when the text does not end with one), so the second scan
    // replaces a per-line memcpy with a byte store.
    memcpy(arena, s.ptr, (size_t)s.len);
    if (bytes > s.len) arena[s.len] = 0;
    start = 0;
    int64_t index = 0;
    while (start < s.len) {
        char *nl = (char *)memchr(arena + start, '\n', (size_t)(s.len - start));
        int64_t end = nl ? (int64_t)(nl - arena) : s.len;
        if (nl) *nl = 0;
        int64_t n = end - start;
        if (n > 0 && arena[start + n - 1] == '\r') n -= 1;
        slots[index] = ae_str_from_parts(arena + start, n, false);
        index += 1;
        if (!nl) break;
        start = end + 1;
    }
    return out;
}
static inline int64_t ae_utf8_len(ae_str s) {
    int64_t count = 0;
    for (int64_t i = 0; i < s.len; i++) {
        if (!ae_utf8_continue_byte((unsigned char)s.ptr[i])) count += 1;
    }
    return count;
}
static inline ae_str ae_utf8_prefix(ae_str s, int64_t n, size_t line, size_t column) {
    if (n < 0) ae_fail_at("character index out of bounds", line, column);
    int64_t at = 0;
    int64_t seen = 0;
    while (at < s.len && seen < n) {
        at += 1;
        while (at < s.len && ae_utf8_continue_byte((unsigned char)s.ptr[at])) at += 1;
        seen += 1;
    }
    return ae_str_alloc_copy(s.ptr, at);
}
static inline bool ae_is_space(unsigned char byte) {
    return byte == ' ' || byte == '\t' || byte == '\n' || byte == '\r' || byte == '\v' || byte == '\f';
}
static inline ae_str ae_str_trim(ae_str s) {
    int64_t start = 0;
    int64_t end = s.len;
    while (start < end && ae_is_space((unsigned char)s.ptr[start])) start += 1;
    while (end > start && ae_is_space((unsigned char)s.ptr[end - 1])) end -= 1;
    return ae_str_alloc_copy(s.ptr + start, end - start);
}
static inline ae_str ae_str_replace(ae_str s, ae_str from, ae_str to, size_t line, size_t column) {
    if (from.len == 0) ae_fail_at("empty separator", line, column);
    // Count the non-overlapping hits once, then build the result in one pass.
    int64_t count = 0;
    int64_t at = 0;
    while (at <= s.len - from.len) {
        const char *hit = (const char *)memchr(s.ptr + at, from.ptr[0], (size_t)(s.len - at - from.len + 1));
        if (!hit) break;
        const int64_t i = (int64_t)(hit - s.ptr);
        if (memcmp(s.ptr + i, from.ptr, (size_t)from.len) == 0) {
            count += 1;
            at = i + from.len;
        } else {
            at = i + 1;
        }
    }
    if (count == 0) return ae_str_alloc_copy(s.ptr, s.len);
    if (to.len > from.len && count > (INT64_MAX - s.len) / (to.len - from.len)) {
        ae_fail_at("string too long", line, column);
    }
    const int64_t out_len = s.len + count * (to.len - from.len);
    char *out = (char *)ae_alloc_try((size_t)out_len + 1u);
    if (!out) ae_fail_at("out of memory", line, column);
    int64_t cursor = 0;
    at = 0;
    while (at <= s.len - from.len) {
        const char *hit = (const char *)memchr(s.ptr + at, from.ptr[0], (size_t)(s.len - at - from.len + 1));
        if (!hit) break;
        const int64_t i = (int64_t)(hit - s.ptr);
        if (memcmp(s.ptr + i, from.ptr, (size_t)from.len) == 0) {
            const int64_t n = i - at;
            if (n > 0) memcpy(out + cursor, s.ptr + at, (size_t)n);
            cursor += n;
            if (to.len > 0) memcpy(out + cursor, to.ptr, (size_t)to.len);
            cursor += to.len;
            at = i + from.len;
        } else {
            at = i + 1;
        }
    }
    if (at < s.len) memcpy(out + cursor, s.ptr + at, (size_t)(s.len - at));
    cursor += s.len - at;
    out[cursor] = 0;
    return ae_str_from_parts(out, cursor, true);
}
static inline ae_str ae_str_repeat(ae_str s, int64_t count, size_t line, size_t column) {
    if (count < 0) ae_fail_at("negative repeat count", line, column);
    if (s.len > 0 && count > INT64_MAX / s.len) ae_fail_at("string too long", line, column);
    const int64_t out_len = s.len * count;
    char *out = (char *)ae_alloc_try((size_t)out_len + 1u);
    if (!out) ae_fail_at("out of memory", line, column);
    for (int64_t i = 0; i < count; i++) {
        if (s.len > 0) memcpy(out + i * s.len, s.ptr, (size_t)s.len);
    }
    out[out_len] = 0;
    return ae_str_from_parts(out, out_len, true);
}
static inline double ae_f64_min(double a, double b) {
    if (isnan(a)) return b;
    if (isnan(b)) return a;
    if (a == 0.0 && b == 0.0) return (signbit(a) && !signbit(b)) ? a : b;
    return a < b ? a : b;
}
static inline double ae_f64_max(double a, double b) {
    if (isnan(a)) return b;
    if (isnan(b)) return a;
    if (a == 0.0 && b == 0.0) return (signbit(a) && !signbit(b)) ? b : a;
    return a > b ? a : b;
}

// Program arguments, stdin/file reads, and portable path helpers. A read
// returns a small status struct so the emitter can build the language's
// ReadResult/WriteResult enums; the trapping forms reuse the same helpers and
// call ae_fail_at with their own position.
// unit: ae_argc_g ae_argv_g
static int64_t ae_argc_g = 0;
static char **ae_argv_g = NULL;
// unit: -
static inline ae_vec ae_args_value(void) {
    ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), ae_str_release_elem);
#ifdef _WIN32
    // ADR-0054: the CRT hands `main` the command line decoded into the ANSI
    // code page, so text the code page cannot represent arrives with '?'
    // placeholders. The command line itself is always UTF-16, so the arguments
    // are re-derived from it once, in UTF-8. The declarations match
    // <windows.h> exactly (including the `dllimport` storage), so a program
    // that also includes the header compiles without a redeclaration warning.
    // Conversion happens on the first read, so a program that never reads its
    // arguments allocates nothing for them (M3.1.01).
    extern __declspec(dllimport) wchar_t *GetCommandLineW(void);
    extern __declspec(dllimport) wchar_t **CommandLineToArgvW(const wchar_t *text, int *count);
    extern __declspec(dllimport) void *LocalFree(void *mem);
    extern __declspec(dllimport) int lstrlenW(const wchar_t *text);
    extern __declspec(dllimport) int WideCharToMultiByte(unsigned page, unsigned long flags, const wchar_t *wide, int units, char *narrow, int bytes, const char *default_char, int *used_default);
    static int converted = 0;
    if (!converted) {
        converted = 1;
        int count = 0;
        wchar_t **tokens = CommandLineToArgvW(GetCommandLineW(), &count);
        if (tokens && count == (int)ae_argc_g) {
            size_t total = 0;
            for (int i = 0; i < count; i++) {
                const int units = lstrlenW(tokens[i]);
                const int bytes = WideCharToMultiByte(65001, 0, tokens[i], units, NULL, 0, NULL, NULL);
                total += (size_t)(bytes > 0 ? bytes : 0) + 1;
            }
            // The conversion blocks live for the program's whole run, like
            // argv itself; the process exit reclaims them (ADR-0016).
            char **utf8 = (char **)malloc((size_t)count * sizeof(char *));
            char *text_block = (char *)malloc(total);
            if (utf8 && text_block) {
                char *cursor = text_block;
                for (int i = 0; i < count; i++) {
                    const int units = lstrlenW(tokens[i]);
                    const int bytes = WideCharToMultiByte(65001, 0, tokens[i], units, NULL, 0, NULL, NULL);
                    if (bytes <= 0) { utf8[i] = ae_argv_g[i]; continue; }
                    WideCharToMultiByte(65001, 0, tokens[i], units, cursor, bytes, NULL, NULL);
                    cursor[bytes] = 0;
                    utf8[i] = cursor;
                    cursor += (size_t)bytes + 1;
                }
                ae_argv_g = utf8;
            } else {
                free(utf8);
                free(text_block);
            }
        }
        if (tokens) LocalFree(tokens);
    }
#endif
    // argv is UTF-8 on every platform by the time this runs: POSIX `main`
    // receives UTF-8 directly and the Windows branch above converts the UTF-16
    // command line once, on first read.
    for (int64_t i = 0; i < ae_argc_g; i++) {
        const char *arg = ae_argv_g[i] ? ae_argv_g[i] : "";
        ae_str value = ae_str_alloc_copy(arg, (int64_t)strlen(arg));
        ae_vec_push(&out, &value);
    }
    return out;
}
#ifdef _WIN32
#include <direct.h>
#include <io.h>
#else
#include <dirent.h>
#include <unistd.h>
#include <fcntl.h>
#endif
// ADR-0054: every path in the language is UTF-8. The Windows CRT decodes a
// narrow path with the ANSI code page, so a path the code page cannot
// represent (a Chinese directory, an emoji) cannot be opened through `fopen`
// or `stat`. These wrappers widen the UTF-8 path to UTF-16 and call the
// wide-character entry point; on POSIX they are the plain calls.
#ifdef _WIN32
// fopen modes: the wide entry point takes wchar_t literals, the POSIX
// macro passes narrow ones straight to fopen (GCC 14 rejects the wide
// form as an incompatible pointer, so the mode travels through a macro
// instead of a spelled literal).
#define AE_FMODE_RB L"rb"
#define AE_FMODE_WB L"wb"
#define AE_FMODE_AB L"ab"
extern __declspec(dllimport) int MultiByteToWideChar(unsigned int codepage, unsigned long flags, const char *text, int length, wchar_t *out, int capacity);
extern __declspec(dllimport) int WideCharToMultiByte(unsigned int codepage, unsigned long flags, const wchar_t *wide, int length, char *narrow, int bytes, const char *default_char, int *used_default);
static inline wchar_t *ae_path_wide(ae_str path) {
    // CP_UTF8 is 65001. One extra unit for the terminator; the caller frees.
    const int units = MultiByteToWideChar(65001, 0, path.ptr, (int)path.len, NULL, 0);
    if (units < 0) return NULL;
    wchar_t *wide = (wchar_t *)malloc(((size_t)units + 1) * sizeof(wchar_t));
    if (!wide) return NULL;
    if (units > 0 && MultiByteToWideChar(65001, 0, path.ptr, (int)path.len, wide, units) != units) {
        free(wide);
        return NULL;
    }
    wide[units] = 0;
    return wide;
}
static inline FILE *ae_path_fopen(ae_str path, const wchar_t *mode) {
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { errno = EINVAL; return NULL; }
    FILE *file = _wfopen(wide, mode);
    free(wide);
    return file;
}
static inline int ae_path_stat(ae_str path, struct _stat64 *info) {
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { errno = EINVAL; return -1; }
    const int status = _wstat64(wide, info);
    free(wide);
    return status;
}
static inline int ae_path_rename(ae_str from, ae_str to) {
    extern int MoveFileExW(const wchar_t *from, const wchar_t *to, unsigned long flags);
    extern unsigned long GetLastError(void);
    wchar_t *wide_from = ae_path_wide(from);
    wchar_t *wide_to = ae_path_wide(to);
    int status = 0;
    if (wide_from && wide_to) {
        // WRITE_THROUGH makes the replacement durable before the call returns.
        if (!MoveFileExW(wide_from, wide_to, 0x1ul | 0x8ul)) {
            const unsigned long error = GetLastError();
            errno = error == 2ul || error == 3ul ? ENOENT : error == 5ul || error == 32ul ? EACCES : EIO;
            status = -1;
        }
    } else {
        errno = EINVAL;
        status = -1;
    }
    free(wide_from);
    free(wide_to);
    return status;
}
static inline int ae_path_remove(ae_str path) {
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { errno = EINVAL; return -1; }
    const int status = _wremove(wide);
    free(wide);
    return status;
}
static inline int ae_path_rmdir(ae_str path) {
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { errno = EINVAL; return -1; }
    const int status = _wrmdir(wide);
    free(wide);
    return status;
}
static inline int ae_path_mkdir(ae_str path) {
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { errno = EINVAL; return -1; }
    const int status = _wmkdir(wide);
    free(wide);
    return status;
}
static inline int ae_path_chdir(ae_str path) {
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { errno = EINVAL; return -1; }
    const int status = _wchdir(wide);
    free(wide);
    return status;
}
#define ae_path_stat_local(info) struct _stat64 info
#else
#define ae_path_fopen(path, mode) fopen((path).ptr, mode)
#define ae_path_stat(path, info) stat((path).ptr, info)
#define ae_path_remove(path) remove((path).ptr)
#define ae_path_rmdir(path) rmdir((path).ptr)
#define ae_path_mkdir(path) mkdir((path).ptr, 0777)
#define ae_path_chdir(path) chdir((path).ptr)
#define ae_path_stat_local(info) struct stat info
#define AE_FMODE_RB "rb"
#define AE_FMODE_WB "wb"
#define AE_FMODE_AB "ab"
static inline int ae_path_rename(ae_str from, ae_str to) {
    char *source = (char *)malloc((size_t)from.len + 1u);
    char *target = (char *)malloc((size_t)to.len + 1u);
    if (!source || !target) {
        free(source);
        free(target);
        errno = ENOMEM;
        return -1;
    }
    memcpy(source, from.ptr, (size_t)from.len);
    source[from.len] = 0;
    memcpy(target, to.ptr, (size_t)to.len);
    target[to.len] = 0;
    const int status = rename(source, target);
    free(source);
    if (status != 0) {
        free(target);
        return -1;
    }
    int64_t slash = to.len;
    while (slash > 0 && to.ptr[slash - 1] != '/' && to.ptr[slash - 1] != '\\') slash--;
    const char *directory = ".";
    char *parent = NULL;
    if (slash > 0) {
        int64_t end = slash > 1 ? slash - 1 : slash;
        parent = (char *)malloc((size_t)end + 1u);
        if (parent) {
            memcpy(parent, to.ptr, (size_t)end);
            parent[end] = 0;
            directory = parent;
        }
    }
    const int dirfd = open(directory, O_RDONLY);
    if (dirfd >= 0) {
        (void)fsync(dirfd);
        (void)close(dirfd);
    }
    free(parent);
    free(target);
    return 0;
}
#endif
typedef struct { int64_t status; ae_str text; ae_str error; } ae_read_result;
static inline ae_str ae_io_error(void) {
    const char *text = strerror(errno);
    if (!text) text = "I/O error";
    return ae_str_alloc_copy(text, (int64_t)strlen(text));
}
static inline int ae_file_sync(FILE *file) {
    if (fflush(file) != 0) return -1;
#ifdef _WIN32
    return _commit(_fileno(file));
#else
    return fsync(fileno(file));
#endif
}
static inline ae_read_result ae_try_read_file_value(ae_str path) {
    ae_read_result out;
    out.status = 0;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
    FILE *file = ae_path_fopen(path, AE_FMODE_RB);
    if (!file) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    if (fseek(file, 0, SEEK_END) != 0) {
        fclose(file);
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    const long size = ftell(file);
    if (size < 0) {
        fclose(file);
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    rewind(file);
    // The first arm catches Linux directories: opening one for reading
    // succeeds, and ftell then reports LONG_MAX. A failed allocation is the
    // try-form's own error, never a trap — the caller asked for a result, not
    // for the process to end.
    if ((uint64_t)size >= (uint64_t)INT64_MAX || SIZE_MAX - (size_t)size < 1u) {
        fclose(file);
        out.status = 1;
        out.error = ae_str_alloc_copy("out of memory", 13);
        return out;
    }
    char *buffer = ae_alloc_try((size_t)size + 1u);
    if (!buffer) {
        fclose(file);
        out.status = 1;
        out.error = ae_str_alloc_copy("out of memory", 13);
        return out;
    }
    const size_t got = fread(buffer, 1, (size_t)size, file);
    fclose(file);
    if (got != (size_t)size) {
        free(buffer);
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    buffer[size] = 0;
    out.text = ae_str_from_parts(buffer, (int64_t)size, true);
    return out;
}
// Bounded binary reads: seek to `offset`, read up to `limit` i64 bytes. The
// `_into` form reports failures through its return value (NULL on success) so
// the try-form builds an Ok/Err enum instead of terminating; the caller
// releases the partially-read vector when the return is not NULL.
static inline const char *ae_read_file_bytes_into(ae_str path, int64_t offset, int64_t limit, ae_vec *result) {
    *result = ae_vec_new(sizeof(int64_t), NULL);
    if (offset < 0) return "negative file read offset";
    if (limit < 0) return "negative file read limit";
    FILE *file = ae_path_fopen(path, AE_FMODE_RB);
    if (!file) return "cannot open file";
#ifdef _WIN32
    const bool seek_failed = _fseeki64(file, offset, SEEK_SET) != 0;
#else
    const bool seek_failed = offset > LONG_MAX || fseek(file, (long)offset, SEEK_SET) != 0;
#endif
    if (seek_failed) {
        fclose(file);
        return "cannot seek file";
    }
    ae_vec out = ae_vec_new(sizeof(int64_t), NULL);
    const char *failure = NULL;
    int64_t remaining = limit;
    unsigned char buffer[4096];
    while (remaining > 0) {
        size_t want = sizeof(buffer);
        if ((int64_t)want > remaining) want = (size_t)remaining;
        size_t read = fread(buffer, 1, want, file);
        for (size_t i = 0; i < read; i++) {
            int64_t byte = buffer[i];
            ae_vec_push(&out, &byte);
        }
        remaining -= (int64_t)read;
        if (read < want) { break; }
    }
    if (ferror(file)) failure = "cannot read file";
    fclose(file);
    if (failure) { ae_vec_release(&out); return failure; }
    *result = out;
    return NULL;
}
static inline ae_vec ae_read_file_bytes_value(ae_str path, int64_t offset, int64_t limit, size_t line, size_t column) {
    ae_vec out;
    const char *failure = ae_read_file_bytes_into(path, offset, limit, &out);
    if (failure) ae_fail_at(failure, line, column);
    return out;
}
static inline ae_read_result ae_try_read_stdin_value(void) {
    ae_read_result out;
    out.status = 0;
    out.error = ae_str_from_parts("", 0, false);
#ifdef _WIN32
    // Windows starts standard input in text mode, which would turn CRLF into
    // LF and make the byte count platform-dependent; the descriptor is
    // switched to binary so the program sees exactly the bytes it was given.
    _setmode(_fileno(stdin), _O_BINARY);
#endif
    size_t capacity = 8192;
    size_t length = 0;
    char *buffer = (char *)malloc(capacity);
    if (!buffer) ae_trap("out of memory");
    errno = 0;
    for (;;) {
        if (length == capacity) {
            capacity *= 2;
            char *grown = (char *)realloc(buffer, capacity);
            if (!grown) {
                free(buffer);
                ae_trap("out of memory");
            }
            buffer = grown;
        }
        const size_t got = fread(buffer + length, 1, capacity - length, stdin);
        length += got;
        if (got == 0) {
            if (ferror(stdin)) {
                free(buffer);
                out.status = 1;
                out.text = ae_str_from_parts("", 0, false);
                out.error = ae_io_error();
                return out;
            }
            break;
        }
    }
    buffer[length] = 0;
    out.text = ae_str_from_parts(buffer, (int64_t)length, true);
    return out;
}
static inline ae_read_result ae_try_read_stdin_line_value(void) {
    ae_read_result out;
    out.status = 0;
    out.error = ae_str_from_parts("", 0, false);
#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY);
#endif
    size_t capacity = 256;
    size_t length = 0;
    char *buffer = (char *)malloc(capacity);
    if (!buffer) ae_trap("out of memory");
    bool saw_any = false;
    errno = 0;
    for (;;) {
        if (length + 1 == capacity) {
            capacity *= 2;
            char *grown = (char *)realloc(buffer, capacity);
            if (!grown) {
                free(buffer);
                ae_trap("out of memory");
            }
            buffer = grown;
        }
        const int ch = fgetc(stdin);
        if (ch == EOF) {
            if (ferror(stdin)) {
                free(buffer);
                out.status = 1;
                out.text = ae_str_from_parts("", 0, false);
                out.error = ae_io_error();
                return out;
            }
            if (!saw_any) {
                free(buffer);
                out.status = 1;
                out.text = ae_str_from_parts("", 0, false);
                out.error = ae_str_from_parts("end of input", 12, false);
                return out;
            }
            break;
        }
        saw_any = true;
        if (ch == '\n') break;
        buffer[length++] = (char)ch;
    }
    if (length > 0 && buffer[length - 1] == '\r') length--;
    buffer[length] = 0;
    out.text = ae_str_from_parts(buffer, (int64_t)length, true);
    return out;
}
static inline ae_str ae_read_file_value(ae_str path, size_t line, size_t column) {
    ae_read_result out = ae_try_read_file_value(path);
    if (out.status != 0) {
        ae_str_release(&out.text);
        ae_str_release(&out.error);
        ae_fail_at("cannot read file", line, column);
    }
    ae_str_release(&out.error);
    return out.text;
}
static inline int64_t ae_write_file_value(ae_str path, ae_str content, size_t line, size_t column) {
    FILE *file = ae_path_fopen(path, AE_FMODE_WB);
    if (!file) ae_fail_at("cannot write file", line, column);
    const size_t written = fwrite(content.ptr, 1, (size_t)content.len, file);
    const int synced = ae_file_sync(file);
    if (fclose(file) != 0 || synced != 0 || written != (size_t)content.len) {
        ae_fail_at("cannot write file", line, column);
    }
    return (int64_t)written;
}
static inline int64_t ae_append_file_value(ae_str path, ae_str content, size_t line, size_t column) {
    FILE *file = ae_path_fopen(path, AE_FMODE_AB);
    if (!file) ae_fail_at("cannot append file", line, column);
    const size_t written = fwrite(content.ptr, 1, (size_t)content.len, file);
    const int synced = ae_file_sync(file);
    if (fclose(file) != 0 || synced != 0 || written != (size_t)content.len) {
        ae_fail_at("cannot append file", line, column);
    }
    return (int64_t)written;
}
static inline bool ae_is_separator(char c) { return c == '/' || c == '\\'; }
typedef struct { int64_t status; int64_t written; ae_str error; } ae_write_result;
static inline ae_write_result ae_try_write_file_value(ae_str path, ae_str content) {
    ae_write_result out;
    out.status = 0;
    out.written = 0;
    out.error = ae_str_from_parts("", 0, false);
    FILE *file = ae_path_fopen(path, AE_FMODE_WB);
    if (!file) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    const size_t written = fwrite(content.ptr, 1, (size_t)content.len, file);
    const int synced = ae_file_sync(file);
    if (fclose(file) != 0 || synced != 0 || written != (size_t)content.len) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    out.written = (int64_t)written;
    return out;
}
static inline bool ae_path_is_absolute(ae_str path) {
    if (path.len == 0) return false;
    if (ae_is_separator(path.ptr[0])) return true;
    return path.len >= 2 && path.ptr[1] == ':';
}
static inline ae_str ae_path_join_value(ae_str dir, ae_str name) {
    if (name.len == 0) return ae_str_alloc_copy(dir.ptr, dir.len);
    if (dir.len == 0) return ae_str_alloc_copy(name.ptr, name.len);
    if (ae_path_is_absolute(name)) return ae_str_alloc_copy(name.ptr, name.len);
    const bool separated = ae_is_separator(dir.ptr[dir.len - 1]);
    const int64_t total = dir.len + name.len + (separated ? 0 : 1);
    char *buffer = ae_str_alloc(total);
    memcpy(buffer, dir.ptr, (size_t)dir.len);
    int64_t at = dir.len;
    if (!separated) buffer[at++] = '/';
    memcpy(buffer + at, name.ptr, (size_t)name.len);
    buffer[total] = 0;
    return ae_str_from_parts(buffer, total, true);
}
static inline ae_str ae_path_name_value(ae_str path) {
    int64_t end = path.len;
    while (end > 1 && ae_is_separator(path.ptr[end - 1])) end--;
    int64_t start = end;
    while (start > 0 && !ae_is_separator(path.ptr[start - 1])) start--;
    if (start == end) return ae_str_alloc_copy(path.ptr, end);
    return ae_str_alloc_copy(path.ptr + start, end - start);
}
static inline ae_str ae_path_parent_value(ae_str path) {
    int64_t end = path.len;
    while (end > 1 && ae_is_separator(path.ptr[end - 1])) end--;
    int64_t at = end;
    while (at > 0 && !ae_is_separator(path.ptr[at - 1])) at--;
    if (at == 0) return ae_str_alloc_copy("", 0);
    int64_t stop = at;
    while (stop > 1 && ae_is_separator(path.ptr[stop - 1])) stop--;
    if (stop == 2 && path.ptr[1] == ':' && at > stop) stop = at;
    if (stop == 1 && ae_is_separator(path.ptr[0])) stop = 1;
    return ae_str_alloc_copy(path.ptr, stop);
}
static inline bool ae_path_exists_value(ae_str path) {
    ae_path_stat_local(info);
    return ae_path_stat(path, &info) == 0;
}
static inline bool ae_path_is_dir_value(ae_str path) {
    ae_path_stat_local(info);
    if (ae_path_stat(path, &info) != 0) return false;
#ifdef _WIN32
    return (info.st_mode & _S_IFDIR) != 0;
#else
    return S_ISDIR(info.st_mode);
#endif
}

// Directory listing, metadata and the mutation family. Results use small
// status structs so the emitter can build DirResult/FileResult/StatusResult.
static inline int ae_name_compare(const void *a, const void *b) {
    const ae_str x = *(const ae_str *)a;
    const ae_str y = *(const ae_str *)b;
    const int64_t common = x.len < y.len ? x.len : y.len;
    const int order = common > 0 ? memcmp(x.ptr, y.ptr, (size_t)common) : 0;
    if (order != 0) return order;
    return (x.len > y.len) - (x.len < y.len);
}
typedef struct { int64_t status; ae_vec names; ae_str error; } ae_dir_result;
static inline ae_dir_result ae_try_list_dir_value(ae_str path) {
    ae_dir_result out;
    out.status = 0;
    out.error = ae_str_from_parts("", 0, false);
    out.names = ae_vec_new((int64_t)sizeof(ae_str), ae_str_release_elem);
    ae_str pattern = ae_path_join_value(path, ae_str_from_parts("*", 1, false));
#ifdef _WIN32
    struct _wfinddata_t entry;
    wchar_t *wide_pattern = ae_path_wide(pattern);
    if (!wide_pattern) {
        out.status = 1;
        out.error = ae_io_error();
        ae_str_release(&pattern);
        return out;
    }
    intptr_t walk = _wfindfirst(wide_pattern, &entry);
    free(wide_pattern);
    if (walk == -1) {
        out.status = 1;
        out.error = ae_io_error();
        ae_str_release(&pattern);
        return out;
    }
    do {
        if (wcscmp(entry.name, L".") == 0 || wcscmp(entry.name, L"..") == 0) continue;
        // The entry name is UTF-16; the language stores UTF-8.
        const int bytes = WideCharToMultiByte(65001, 0, entry.name, -1, NULL, 0, NULL, NULL);
        if (bytes <= 0) continue;
        char *narrow = (char *)malloc((size_t)bytes);
        if (!narrow) { out.status = 1; out.error = ae_io_error(); break; }
        WideCharToMultiByte(65001, 0, entry.name, -1, narrow, bytes, NULL, NULL);
        ae_str name = ae_str_from_parts(narrow, (int64_t)(bytes - 1), true);
        ae_vec_push(&out.names, &name);
    } while (_wfindnext(walk, &entry) == 0);
    _findclose(walk);
#else
    DIR *walk = opendir(path.ptr);
    if (!walk) {
        out.status = 1;
        out.error = ae_io_error();
        ae_str_release(&pattern);
        return out;
    }
    struct dirent *entry;
    while ((entry = readdir(walk)) != NULL) {
        if (strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0) continue;
        ae_str name = ae_str_alloc_copy(entry->d_name, (int64_t)strlen(entry->d_name));
        ae_vec_push(&out.names, &name);
    }
    closedir(walk);
#endif
    ae_str_release(&pattern);
    if (out.names.len > 1) {
        qsort(out.names.data, (size_t)out.names.len, sizeof(ae_str), ae_name_compare);
    }
    return out;
}
typedef struct {
    int64_t status;
    int64_t size;
    int64_t mtime;
    bool is_dir;
    ae_str error;
} ae_file_info_result;
static inline ae_file_info_result ae_try_file_info_value(ae_str path) {
    ae_file_info_result out;
    out.status = 0;
    out.size = 0;
    out.mtime = 0;
    out.is_dir = false;
    out.error = ae_str_from_parts("", 0, false);
    errno = 0;
    ae_path_stat_local(info);
    if (ae_path_stat(path, &info) != 0) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    out.size = (int64_t)info.st_size;
    out.mtime = (int64_t)info.st_mtime;
#ifdef _WIN32
    out.is_dir = (info.st_mode & _S_IFDIR) != 0;
#else
    out.is_dir = S_ISDIR(info.st_mode);
#endif
    return out;
}
typedef struct { int64_t status; ae_str error; } ae_status_result;
static inline ae_status_result ae_status_ok_value(void) {
    ae_status_result out;
    out.status = 0;
    out.error = ae_str_from_parts("", 0, false);
    return out;
}
static inline ae_status_result ae_status_fail_value(ae_str error) {
    ae_status_result out;
    out.status = 1;
    out.error = error;
    return out;
}
static inline ae_status_result ae_try_copy_file_value(ae_str from, ae_str to) {
    errno = 0;
    FILE *source = ae_path_fopen(from, AE_FMODE_RB);
    if (!source) return ae_status_fail_value(ae_io_error());
    FILE *target = ae_path_fopen(to, AE_FMODE_WB);
    if (!target) {
        fclose(source);
        return ae_status_fail_value(ae_io_error());
    }
    bool failed = false;
    char buffer[65536];
    size_t read = 0;
    while ((read = fread(buffer, 1, sizeof buffer, source)) > 0) {
        if (fwrite(buffer, 1, read, target) != read) {
            failed = true;
            break;
        }
    }
    if (!failed && ferror(source)) failed = true;
    if (fclose(source) != 0 && !failed) failed = true;
    if (fclose(target) != 0 && !failed) failed = true;
    if (failed) return ae_status_fail_value(ae_io_error());
    return ae_status_ok_value();
}

// Symbolic links as text: the target of a link, a canonical path, and link
// creation. The POSIX calls work on the NUL-terminated copy; Windows reads the
// reparse point the link is stored as.
#ifdef _WIN32
extern void *CreateFileW(const wchar_t *path, unsigned long access, unsigned long share, void *security, unsigned long disposition, unsigned long flags, void *template_file);
extern int CloseHandle(void *handle);
extern int DeviceIoControl(void *device, unsigned long code, void *in, unsigned long in_size, void *out, unsigned long out_size, unsigned long *returned, void *overlapped);
extern unsigned long GetFinalPathNameByHandleW(void *handle, wchar_t *path, unsigned long capacity, unsigned long flags);
extern unsigned char CreateSymbolicLinkW(const wchar_t *link, const wchar_t *target, unsigned long flags);
extern unsigned long GetLastError(void);
#endif

static inline char *ae_path_narrow(ae_str path) {
    char *narrow = (char *)ae_alloc_try((size_t)path.len + 1u);
    if (!narrow) return NULL;
    memcpy(narrow, path.ptr, (size_t)path.len);
    narrow[path.len] = 0;
    return narrow;
}

static inline ae_read_result ae_try_read_link_value(ae_str path) {
    ae_read_result out;
    out.status = 1;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
#ifndef _WIN32
    char *narrow = ae_path_narrow(path);
    if (!narrow) { out.error = ae_str_from_parts("out of memory", 13, false); return out; }
    size_t capacity = 256;
    for (;;) {
        char *buffer = (char *)malloc(capacity);
        if (!buffer) {
            free(narrow);
            out.error = ae_str_from_parts("out of memory", 13, false);
            return out;
        }
        const ssize_t length = readlink(narrow, buffer, capacity);
        if (length < 0) {
            free(buffer);
            free(narrow);
            out.error = ae_io_error();
            return out;
        }
        if ((size_t)length < capacity) {
            buffer[length] = 0;
            free(narrow);
            out.status = 0;
            out.text = ae_str_from_parts(buffer, (int64_t)length, true);
            return out;
        }
        free(buffer);
        if (capacity >= 1048576u) {
            free(narrow);
            out.error = ae_str_from_parts("symbolic link target is too long", 32, false);
            return out;
        }
        capacity *= 2;
    }
#else
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { out.error = ae_str_from_parts("invalid path", 12, false); return out; }
    void *handle = CreateFileW(wide, 0x80000000ul, 0x7ul, NULL, 3ul, 0x02200000ul, NULL);
    free(wide);
    if (handle == (void *)-1) { out.error = ae_io_error(); return out; }
    unsigned long capacity = 16384;
    unsigned char *buffer = NULL;
    unsigned long got = 0;
    for (;;) {
        unsigned char *grown = (unsigned char *)realloc(buffer, capacity);
        if (!grown) {
            free(buffer);
            CloseHandle(handle);
            out.error = ae_str_from_parts("out of memory", 13, false);
            return out;
        }
        buffer = grown;
        got = 0;
        if (DeviceIoControl(handle, 0x000900A4ul, NULL, 0, buffer, capacity, &got, NULL)) break;
        if (GetLastError() == 234ul && capacity < 1048576ul) {
            capacity = got > capacity ? got : capacity * 2u;
            continue;
        }
        free(buffer);
        CloseHandle(handle);
        out.error = ae_io_error();
        return out;
    }
    CloseHandle(handle);
    if (got < 16) {
        free(buffer);
        out.error = ae_str_from_parts("invalid symbolic link reparse data", 37, false);
        return out;
    }
    unsigned long tag = 0;
    memcpy(&tag, buffer, 4);
    if (tag != 0xA000000Cu && tag != 0x80000003u) {
        free(buffer);
        out.error = ae_str_from_parts("not a symbolic link", 19, false);
        return out;
    }
    unsigned short sub_off = 0, sub_len = 0, print_off = 0, print_len = 0;
    memcpy(&sub_off, buffer + 8, 2);
    memcpy(&sub_len, buffer + 10, 2);
    memcpy(&print_off, buffer + 12, 2);
    memcpy(&print_len, buffer + 14, 2);
    const size_t path_at = tag == 0xA000000Cu ? 20u : 16u;
    if (got < path_at) {
        free(buffer);
        out.error = ae_str_from_parts("invalid symbolic link reparse data", 37, false);
        return out;
    }
    const size_t text_bytes = (size_t)got - path_at;
    const size_t chosen_off = print_len > 0 ? (size_t)print_off : (size_t)sub_off;
    const size_t chosen_len = print_len > 0 ? (size_t)print_len : (size_t)sub_len;
    if ((chosen_off & 1u) != 0 || (chosen_len & 1u) != 0
        || chosen_off > text_bytes || chosen_len > text_bytes - chosen_off) {
        free(buffer);
        out.error = ae_str_from_parts("invalid symbolic link reparse data", 37, false);
        return out;
    }
    const wchar_t *text = (const wchar_t *)(buffer + path_at);
    const wchar_t *chosen = text + chosen_off / 2;
    int chars = (int)(chosen_len / 2);
    int bytes = WideCharToMultiByte(65001, 0, chosen, chars, NULL, 0, NULL, NULL);
    if (bytes <= 0) { free(buffer); out.error = ae_io_error(); return out; }
    char *narrow = ae_str_alloc(bytes);
    WideCharToMultiByte(65001, 0, chosen, chars, narrow, bytes, NULL, NULL);
    free(buffer);
    out.status = 0;
    out.text = ae_str_from_parts(narrow, bytes, true);
    return out;
#endif
}

static inline ae_read_result ae_try_real_path_value(ae_str path) {
    ae_read_result out;
    out.status = 1;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
#ifndef _WIN32
    char *narrow = ae_path_narrow(path);
    if (!narrow) { out.error = ae_str_from_parts("out of memory", 13, false); return out; }
    char *resolved = realpath(narrow, NULL);
    free(narrow);
    if (!resolved) {
        out.error = ae_io_error();
        return out;
    }
    const int64_t length = (int64_t)strlen(resolved);
    char *copy = ae_str_alloc(length);
    memcpy(copy, resolved, (size_t)length);
    free(resolved);
    out.status = 0;
    out.text = ae_str_from_parts(copy, length, true);
    return out;
#else
    wchar_t *wide = ae_path_wide(path);
    if (!wide) { out.error = ae_str_from_parts("invalid path", 12, false); return out; }
    void *handle = CreateFileW(wide, 0x80000000ul, 0x7ul, NULL, 3ul, 0x02000000ul, NULL);
    free(wide);
    if (handle == (void *)-1) { out.error = ae_io_error(); return out; }
    unsigned long capacity = GetFinalPathNameByHandleW(handle, NULL, 0, 0);
    if (capacity == 0 || capacity >= 1048576ul) {
        CloseHandle(handle);
        out.error = ae_io_error();
        return out;
    }
    wchar_t *resolved = (wchar_t *)malloc(((size_t)capacity + 1u) * sizeof(wchar_t));
    if (!resolved) {
        CloseHandle(handle);
        out.error = ae_str_from_parts("out of memory", 13, false);
        return out;
    }
    unsigned long length = GetFinalPathNameByHandleW(handle, resolved, capacity + 1u, 0);
    CloseHandle(handle);
    if (length == 0 || length > capacity) { free(resolved); out.error = ae_io_error(); return out; }
    unsigned long start = 0;
    if (length >= 4 && resolved[0] == L'\\' && resolved[1] == L'\\' && resolved[2] == L'?' && resolved[3] == L'\\') start = 4;
    int bytes = WideCharToMultiByte(65001, 0, resolved + start, (int)(length - start), NULL, 0, NULL, NULL);
    if (bytes < 0) { free(resolved); out.error = ae_io_error(); return out; }
    char *narrow = ae_str_alloc(bytes);
    WideCharToMultiByte(65001, 0, resolved + start, (int)(length - start), narrow, bytes, NULL, NULL);
    free(resolved);
    out.status = 0;
    out.text = ae_str_from_parts(narrow, bytes, true);
    return out;
#endif
}

static inline ae_status_result ae_try_symlink_value(ae_str target, ae_str link) {
#ifndef _WIN32
    char *from = ae_path_narrow(target);
    char *to = ae_path_narrow(link);
    if (!from || !to) {
        free(from);
        free(to);
        return ae_status_fail_value(ae_str_from_parts("out of memory", 13, false));
    }
    errno = 0;
    const int status = symlink(from, to);
    free(from);
    free(to);
    if (status != 0) return ae_status_fail_value(ae_io_error());
    return ae_status_ok_value();
#else
    wchar_t *from = ae_path_wide(target);
    wchar_t *to = ae_path_wide(link);
    if (!from || !to) {
        free(from);
        free(to);
        return ae_status_fail_value(ae_str_from_parts("invalid path", 12, false));
    }
    // ALLOW_UNPRIVILEGED_CREATE when the OS supports it; directory targets
    // additionally require SYMBOLIC_LINK_FLAG_DIRECTORY.
    unsigned long flags = (ae_path_is_dir_value(target) ? 0x1ul : 0ul) | 0x2ul;
    unsigned char created = CreateSymbolicLinkW(to, from, flags);
    if (!created) created = CreateSymbolicLinkW(to, from, flags & ~0x2ul);
    free(from);
    free(to);
    if (!created) {
        if (GetLastError() == 1314ul) return ae_status_fail_value(ae_str_from_parts("symlink privilege not held", 26, false));
        return ae_status_fail_value(ae_io_error());
    }
    return ae_status_ok_value();
#endif
}

static inline ae_write_result ae_try_append_file_value(ae_str path, ae_str content) {
    // Appending reports the byte count like writing does: the language's
    // `try_append_file` returns a WriteResult, not a payload-less status.
    ae_write_result out;
    out.status = 0;
    out.written = 0;
    out.error = ae_str_from_parts("", 0, false);
    errno = 0;
    FILE *file = ae_path_fopen(path, AE_FMODE_AB);
    if (!file) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    const size_t written = fwrite(content.ptr, 1, (size_t)content.len, file);
    const int synced = ae_file_sync(file);
    if (fclose(file) != 0 || synced != 0 || written != (size_t)content.len) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    out.written = (int64_t)written;
    return out;
}
static inline ae_status_result ae_try_rename_path_value(ae_str from, ae_str to) {
    errno = 0;
    if (ae_path_rename(from, to) != 0) return ae_status_fail_value(ae_io_error());
    return ae_status_ok_value();
}
static inline ae_status_result ae_try_remove_file_value(ae_str path) {
    if (ae_path_is_dir_value(path)) {
        return ae_status_fail_value(ae_str_alloc_copy(
            "cannot remove a directory with try_remove_file",
            (int64_t)strlen("cannot remove a directory with try_remove_file")
        ));
    }
    errno = 0;
    if (ae_path_remove(path) != 0) return ae_status_fail_value(ae_io_error());
    return ae_status_ok_value();
}
static inline ae_status_result ae_try_remove_dir_value(ae_str path) {
    errno = 0;
    if (ae_path_rmdir(path) != 0) return ae_status_fail_value(ae_io_error());
    return ae_status_ok_value();
}
static inline ae_read_result ae_try_env_value(ae_str name) {
    ae_read_result out;
    out.status = 0;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
    // An empty name is a caller mistake, not a missing variable; `getenv("")`
    // would otherwise report the same "not set" as a real absence.
    if (name.len == 0) {
        out.status = 1;
        out.error = ae_str_alloc_copy("variable name is empty", (int64_t)strlen("variable name is empty"));
        return out;
    }
    const char *value = getenv(name.ptr);
    if (!value) {
        out.status = 1;
        out.error = ae_str_alloc_copy("variable not set", (int64_t)strlen("variable not set"));
        return out;
    }
    // A variable that exists but holds nothing is a value, not an error.
    out.text = ae_str_alloc_copy(value, (int64_t)strlen(value));
    return out;
}
static inline ae_read_result ae_try_cwd_value(void) {
    ae_read_result out;
    out.status = 0;
    out.error = ae_str_from_parts("", 0, false);
#ifdef _WIN32
    // The working directory is read through the wide entry point: the narrow
    // `_getcwd` hands back ANSI-code-page bytes, so a directory the code page
    // cannot represent arrives mangled and every later stat on it fails.
    extern __declspec(dllimport) unsigned long GetCurrentDirectoryW(unsigned long length, wchar_t *buffer);
    const unsigned long needed = GetCurrentDirectoryW(0, NULL);
    if (needed == 0) {
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    wchar_t *wide = (wchar_t *)malloc((size_t)needed * sizeof(wchar_t));
    if (!wide) ae_trap("out of memory");
    const unsigned long length = GetCurrentDirectoryW(needed, wide);
    if (length == 0 || length >= needed) {
        free(wide);
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    const int bytes = WideCharToMultiByte(65001, 0, wide, (int)length, NULL, 0, NULL, NULL);
    if (bytes <= 0) {
        free(wide);
        out.status = 1;
        out.error = ae_io_error();
        return out;
    }
    char *buffer = (char *)malloc((size_t)bytes + 1u);
    if (!buffer) {
        free(wide);
        ae_trap("out of memory");
    }
    WideCharToMultiByte(65001, 0, wide, (int)length, buffer, bytes, NULL, NULL);
    free(wide);
    const int64_t got = bytes;
#else
    size_t capacity = 256;
    char *buffer = (char *)malloc(capacity);
    if (!buffer) ae_trap("out of memory");
    int64_t got = 0;
    for (;;) {
        if (getcwd(buffer, capacity)) {
            got = (int64_t)strlen(buffer);
            break;
        }
        if (errno != ERANGE || capacity > ((size_t)-1) / 2) {
            free(buffer);
            out.status = 1;
            out.error = ae_io_error();
            return out;
        }
        capacity *= 2;
        char *grown = (char *)realloc(buffer, capacity);
        if (!grown) {
            free(buffer);
            ae_trap("out of memory");
        }
        buffer = grown;
    }
#endif
    // Unify separators so path_join and friends see one form.
    for (int64_t i = 0; i < got; i++) {
        if (buffer[i] == '\\') buffer[i] = '/';
    }
    buffer[got] = 0;
    out.text = ae_str_from_parts(buffer, got, true);
    return out;
}
static inline int64_t ae_now_s(void) { return (int64_t)time(NULL); }
static inline int64_t ae_now_ms(void) {
#ifdef _WIN32
    struct { unsigned long low; unsigned long high; } file_time;
    extern void GetSystemTimeAsFileTime(void *);
    GetSystemTimeAsFileTime(&file_time);
    const uint64_t ticks = ((uint64_t)file_time.high << 32) | (uint64_t)file_time.low;
    return (int64_t)(ticks / UINT64_C(10000) - UINT64_C(11644473600000));
#else
    struct timespec ts;
    timespec_get(&ts, TIME_UTC);
    return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
#endif
}
static inline int64_t ae_mono_ms(void) {
#ifdef _WIN32
    extern unsigned long long __stdcall GetTickCount64(void);
    return (int64_t)GetTickCount64();
#else
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) return 0;
    return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000);
#endif
}
static inline int64_t ae_sleep_ms_value(int64_t ms) {
    if (ms <= 0) return 0;
#ifdef _WIN32
    extern void __stdcall Sleep(unsigned long ms);
    Sleep((unsigned long)ms);
#else
    struct timespec ts;
    ts.tv_sec = (time_t)(ms / 1000);
    ts.tv_nsec = (long)((ms % 1000) * 1000000L);
    nanosleep(&ts, NULL);
#endif
    return ms;
}
static inline ae_status_result ae_try_create_dir_value(ae_str path) {
    if (path.len == 0) {
        return ae_status_fail_value(ae_str_alloc_copy("empty path", (int64_t)strlen("empty path")));
    }
    errno = 0;
    char *buffer = ae_str_alloc(path.len);
    memcpy(buffer, path.ptr, (size_t)path.len);
    buffer[path.len] = 0;
    ae_status_result out = ae_status_ok_value();
    for (int64_t at = 1; at <= path.len; at++) {
        if (at < path.len && !ae_is_separator(buffer[at])) continue;
        const char saved = buffer[at];
        buffer[at] = 0;
#ifdef _WIN32
        const bool skip = (at == 2 && buffer[1] == ':');
#else
        const bool skip = false;
#endif
        if (!skip) {
            if (!ae_path_is_dir_value(ae_str_from_parts(buffer, at, false))) {
                if (ae_path_mkdir(ae_str_from_parts(buffer, at, false)) != 0) {
                    if (errno != EEXIST) {
                        out = ae_status_fail_value(ae_io_error());
                        buffer[at] = saved;
                        break;
                    }
                }
            }
        }
        buffer[at] = saved;
    }
    free(buffer);
    return out;
}
static inline ae_status_result ae_try_set_cwd_value(ae_str path) {
    errno = 0;
    if (ae_path_chdir(path) != 0) return ae_status_fail_value(ae_io_error());
    return ae_status_ok_value();
}

// ---- Hash maps: string keys, i64-bit values --------------------------------
// Open addressing with linear probing. The value slot stores i64 bits, so the
// same table serves map[string, i64] and map[string, f64] (the emitter
// bit-casts the value); a parallel state array keeps slots packed. A deleted
// slot keeps probing alive until the next rehash.
typedef struct { ae_str key; int64_t value; } ae_map_slot;
typedef struct {
    ae_map_slot *slots;
    unsigned char *states;
    int64_t cap;
    int64_t len;
    int64_t used;
} ae_map;
#define AE_MAP_EMPTY 0
#define AE_MAP_FULL 1
#define AE_MAP_DELETED 2
#define AE_MAP_TAG(h) ((unsigned char)(0x80u | ((uint64_t)(h) >> 57)))
#define AE_MAP_IS_FULL(s) (((s) & 0x80u) != 0)
static inline ae_map ae_map_new(void) {
    ae_map m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
static inline uint64_t ae_map_hash(ae_str key) {
    uint64_t hash = UINT64_C(1469598103934665603);
    for (int64_t i = 0; i < key.len; i++) {
        hash ^= (uint64_t)(unsigned char)key.ptr[i];
        hash *= UINT64_C(1099511628211);
    }
    return hash;
}
static inline int64_t ae_map_slot_of(ae_str key, int64_t cap) {
    return (int64_t)(ae_map_hash(key) & (uint64_t)(cap - 1));
}
static inline int64_t ae_map_find(const ae_map *m, ae_str key) {
    if (m->cap == 0) return -1;
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == tag && ae_str_eq(m->slots[at].key, key)) return at;
        at = (at + 1) & mask;
    }
    return -1;
}
static void ae_map_grow(ae_map *m) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_trap("map too large");
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    ae_map_slot *slots = (ae_map_slot *)malloc((size_t)cap * sizeof(ae_map_slot));
    unsigned char *states = (unsigned char *)malloc((size_t)cap);
    if (!slots || !states) ae_trap("out of memory");
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    const int64_t mask = cap - 1;
    for (int64_t i = 0; i < m->cap; i++) {
        const unsigned char st = m->states[i];
        if (!AE_MAP_IS_FULL(st)) continue;
        int64_t at = (int64_t)(ae_map_hash(m->slots[i].key) & (uint64_t)mask);
        while (AE_MAP_IS_FULL(states[at])) at = (at + 1) & mask;
        slots[at] = m->slots[i];
        states[at] = st;
    }
    free(m->slots);
    free(m->states);
    m->slots = slots;
    m->states = states;
    m->cap = cap;
    m->used = m->len;
}
static inline void ae_map_put(ae_map *m, ae_str key, int64_t value) {
    if ((m->used + 1) * 2 >= m->cap) ae_map_grow(m);
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (state == tag && ae_str_eq(m->slots[at].key, key)) {
            m->slots[at].value = value;
            return;
        }
        at = (at + 1) & mask;
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = ae_str_alloc_copy(key.ptr, key.len);
    m->slots[at].value = value;
    m->states[at] = tag;
    m->len += 1;
}
static inline int64_t ae_map_inc(ae_map *m, ae_str key, int64_t delta) {
    if ((m->used + 1) * 2 >= m->cap) ae_map_grow(m);
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (state == tag && ae_str_eq(m->slots[at].key, key)) {
            m->slots[at].value += delta;
            return m->slots[at].value;
        }
        at = (at + 1) & mask;
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = ae_str_alloc_copy(key.ptr, key.len);
    m->slots[at].value = delta;
    m->states[at] = tag;
    m->len += 1;
    return delta;
}
static inline double ae_map_inc_f64(ae_map *m, ae_str key, double delta) {
    if ((m->used + 1) * 2 >= m->cap) ae_map_grow(m);
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (state == tag && ae_str_eq(m->slots[at].key, key)) {
            double current;
            memcpy(&current, &m->slots[at].value, sizeof current);
            current += delta;
            memcpy(&m->slots[at].value, &current, sizeof current);
            return current;
        }
        at = (at + 1) & mask;
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = ae_str_alloc_copy(key.ptr, key.len);
    memcpy(&m->slots[at].value, &delta, sizeof delta);
    m->states[at] = tag;
    m->len += 1;
    return delta;
}
static inline bool ae_map_lookup(const ae_map *m, ae_str key, int64_t *out) {
    const int64_t at = ae_map_find(m, key);
    if (at < 0) return false;
    if (out) *out = m->slots[at].value;
    return true;
}
static inline bool ae_map_has(const ae_map *m, ae_str key) {
    return ae_map_find(m, key) >= 0;
}
static inline bool ae_map_remove(ae_map *m, ae_str key) {
    const int64_t at = ae_map_find(m, key);
    if (at < 0) return false;
    ae_str_release(&m->slots[at].key);
    m->slots[at].value = 0;
    m->states[at] = AE_MAP_DELETED;
    m->len -= 1;
    return true;
}
static inline int64_t ae_map_len(const ae_map *m) { return m->len; }
static inline int ae_map_cmp_key(const void *a, const void *b) {
    const ae_str x = *(const ae_str *)a;
    const ae_str y = *(const ae_str *)b;
    const int64_t common = x.len < y.len ? x.len : y.len;
    const int order = common > 0 ? memcmp(x.ptr, y.ptr, (size_t)common) : 0;
    if (order != 0) return order;
    return (x.len > y.len) - (x.len < y.len);
}
static inline ae_vec ae_map_keys(const ae_map *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), ae_str_release_elem);
    for (int64_t i = 0; i < m->cap; i++) {
        if (!AE_MAP_IS_FULL(m->states[i])) continue;
        ae_str key = ae_str_alloc_copy(m->slots[i].key.ptr, m->slots[i].key.len);
        ae_vec_push(&out, &key);
    }
    // keys() is byte-order sorted, like the main runtime.
    if (out.len > 1) qsort(out.data, (size_t)out.len, sizeof(ae_str), ae_map_cmp_key);
    return out;
}
static inline void ae_map_release(ae_map *m) {
    for (int64_t i = 0; i < m->cap; i++) {
        if (AE_MAP_IS_FULL(m->states[i])) ae_str_release(&m->slots[i].key);
    }
    free(m->slots);
    free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static inline ae_map ae_map_take(ae_map *m) {
    ae_map out = *m;
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
    return out;
}
static inline void ae_map_release_elem(void *p) { ae_map_release((ae_map *)p); }
static inline void ae_map_copy_copy(void *dst, const void *src) {
    const ae_map *from = src;
    ae_map *to = dst;
    *to = ae_map_new();
    for (int64_t i = 0; i < from->cap; i++) {
        if (!AE_MAP_IS_FULL(from->states[i])) continue;
        ae_map_put(to, from->slots[i].key, from->slots[i].value);
    }
}


// ---- String-valued hash maps -------------------------------------------------
// The same open-addressing table as the scalar map, with an owned ae_str in
// the value slot. A put copies both strings (the table owns fresh storage, so
// it never aliases program values); a get copies the value out for the
// ReadResult Ok payload; overwrites and removals release the old pair.
typedef struct { ae_str key; ae_str value; } ae_maps_slot;
typedef struct {
    ae_maps_slot *slots;
    unsigned char *states;
    int64_t cap;
    int64_t len;
    int64_t used;
} ae_maps;
static inline ae_maps ae_maps_new(void) {
    ae_maps m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
static inline int64_t ae_maps_find(const ae_maps *m, ae_str key) {
    if (m->cap == 0) return -1;
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == tag && ae_str_eq(m->slots[at].key, key)) return at;
        at = (at + 1) & mask;
    }
    return -1;
}
static void ae_maps_grow(ae_maps *m) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_trap("map too large");
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    ae_maps_slot *slots = (ae_maps_slot *)malloc((size_t)cap * sizeof(ae_maps_slot));
    unsigned char *states = (unsigned char *)malloc((size_t)cap);
    if (!slots || !states) ae_trap("out of memory");
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    const int64_t mask = cap - 1;
    for (int64_t i = 0; i < m->cap; i++) {
        const unsigned char st = m->states[i];
        if (!AE_MAP_IS_FULL(st)) continue;
        int64_t at = (int64_t)(ae_map_hash(m->slots[i].key) & (uint64_t)mask);
        while (AE_MAP_IS_FULL(states[at])) at = (at + 1) & mask;
        slots[at] = m->slots[i];
        states[at] = st;
    }
    free(m->slots);
    free(m->states);
    m->slots = slots;
    m->states = states;
    m->cap = cap;
    m->used = m->len;
}
static inline void ae_maps_put(ae_maps *m, ae_str key, ae_str value) {
    if ((m->used + 1) * 2 >= m->cap) ae_maps_grow(m);
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (state == tag && ae_str_eq(m->slots[at].key, key)) {
            ae_str fresh = ae_str_alloc_copy(value.ptr, value.len);
            ae_str_release(&m->slots[at].value);
            m->slots[at].value = fresh;
            return;
        }
        at = (at + 1) & mask;
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = ae_str_alloc_copy(key.ptr, key.len);
    m->slots[at].value = ae_str_alloc_copy(value.ptr, value.len);
    m->states[at] = tag;
    m->len += 1;
}
static inline bool ae_maps_get_copy(const ae_maps *m, ae_str key, ae_str *out) {
    const int64_t at = ae_maps_find(m, key);
    if (at < 0) return false;
    *out = ae_str_alloc_copy(m->slots[at].value.ptr, m->slots[at].value.len);
    return true;
}
static inline bool ae_maps_has(const ae_maps *m, ae_str key) {
    return ae_maps_find(m, key) >= 0;
}
static inline bool ae_maps_remove(ae_maps *m, ae_str key) {
    const int64_t at = ae_maps_find(m, key);
    if (at < 0) return false;
    ae_str_release(&m->slots[at].key);
    ae_str_release(&m->slots[at].value);
    m->states[at] = AE_MAP_DELETED;
    m->len -= 1;
    return true;
}
static inline int64_t ae_maps_len(const ae_maps *m) { return m->len; }
static inline ae_vec ae_maps_keys(const ae_maps *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), ae_str_release_elem);
    for (int64_t i = 0; i < m->cap; i++) {
        if (!AE_MAP_IS_FULL(m->states[i])) continue;
        ae_str key = ae_str_alloc_copy(m->slots[i].key.ptr, m->slots[i].key.len);
        ae_vec_push(&out, &key);
    }
    if (out.len > 1) qsort(out.data, (size_t)out.len, sizeof(ae_str), ae_map_cmp_key);
    return out;
}
static inline void ae_maps_release(ae_maps *m) {
    for (int64_t i = 0; i < m->cap; i++) {
        if (AE_MAP_IS_FULL(m->states[i])) {
            ae_str_release(&m->slots[i].key);
            ae_str_release(&m->slots[i].value);
        }
    }
    free(m->slots);
    free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static inline ae_maps ae_maps_take(ae_maps *m) {
    ae_maps out = *m;
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
    return out;
}
static inline void ae_maps_release_elem(void *p) { ae_maps_release((ae_maps *)p); }
static inline void ae_maps_copy_copy(void *dst, const void *src) {
    const ae_maps *from = src;
    ae_maps *to = dst;
    *to = ae_maps_new();
    for (int64_t i = 0; i < from->cap; i++) {
        if (!AE_MAP_IS_FULL(from->states[i])) continue;
        ae_maps_put(to, from->slots[i].key, from->slots[i].value);
    }
}


// ---- i64-keyed hash maps ----------------------------------------------------
// The same open-addressing table as the string-keyed families, with an int64
// key (map[i64, i64] and map[i64, string]). keys() sorts numerically, matching
// the interpreter's ordering.
typedef struct { int64_t key; int64_t value; } ae_imap_slot;
typedef struct {
    ae_imap_slot *slots;
    unsigned char *states;
    int64_t cap;
    int64_t len;
    int64_t used;
} ae_imap;
static inline ae_imap ae_imap_new(void) {
    ae_imap m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
static inline uint64_t ae_imap_hash(int64_t key) {
    uint64_t x = (uint64_t)key;
    x ^= x >> 33;
    x *= UINT64_C(0xff51afd7ed558ccd);
    x ^= x >> 33;
    x *= UINT64_C(0xc4ceb9fe1a85ec53);
    x ^= x >> 33;
    return x;
}
static inline int64_t ae_imap_slot_of(int64_t key, int64_t cap) {
    return (int64_t)(ae_imap_hash(key) & (uint64_t)(cap - 1));
}
static inline int64_t ae_imap_find(const ae_imap *m, int64_t key) {
    if (m->cap == 0) return -1;
    int64_t at = ae_imap_slot_of(key, m->cap);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == AE_MAP_FULL && m->slots[at].key == key) return at;
        at = (at + 1) & (m->cap - 1);
    }
    return -1;
}
static inline void ae_imap_grow(ae_imap *m) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_trap("map too large");
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    ae_imap_slot *slots = (ae_imap_slot *)malloc((size_t)cap * sizeof(ae_imap_slot));
    unsigned char *states = (unsigned char *)malloc((size_t)cap);
    if (!slots || !states) ae_trap("out of memory");
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        int64_t at = ae_imap_slot_of(m->slots[i].key, cap);
        while (states[at] == AE_MAP_FULL) at = (at + 1) & (cap - 1);
        slots[at] = m->slots[i];
        states[at] = AE_MAP_FULL;
    }
    free(m->slots);
    free(m->states);
    m->slots = slots;
    m->states = states;
    m->cap = cap;
    m->used = m->len;
}
static inline void ae_imap_put(ae_imap *m, int64_t key, int64_t value) {
    ae_imap_grow(m);
    int64_t at = ae_imap_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (m->slots[at].key == key) {
            m->slots[at].value = value;
            return;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = key;
    m->slots[at].value = value;
    m->states[at] = AE_MAP_FULL;
    m->len += 1;
}
static inline int64_t ae_imap_inc(ae_imap *m, int64_t key, int64_t delta) {
    ae_imap_grow(m);
    int64_t at = ae_imap_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (m->slots[at].key == key) {
            m->slots[at].value += delta;
            return m->slots[at].value;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = key;
    m->slots[at].value = delta;
    m->states[at] = AE_MAP_FULL;
    m->len += 1;
    return delta;
}
static inline bool ae_imap_lookup(const ae_imap *m, int64_t key, int64_t *out) {
    const int64_t at = ae_imap_find(m, key);
    if (at < 0) return false;
    if (out) *out = m->slots[at].value;
    return true;
}
static inline bool ae_imap_has(const ae_imap *m, int64_t key) {
    return ae_imap_find(m, key) >= 0;
}
static inline bool ae_imap_remove(ae_imap *m, int64_t key) {
    const int64_t at = ae_imap_find(m, key);
    if (at < 0) return false;
    m->slots[at].value = 0;
    m->states[at] = AE_MAP_DELETED;
    m->len -= 1;
    return true;
}
static inline int64_t ae_imap_len(const ae_imap *m) { return m->len; }
static inline int ae_imap_cmp_key(const void *a, const void *b) {
    const int64_t x = *(const int64_t *)a;
    const int64_t y = *(const int64_t *)b;
    return (x > y) - (x < y);
}
static inline ae_vec ae_imap_keys(const ae_imap *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(int64_t), NULL);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        ae_vec_push(&out, &m->slots[i].key);
    }
    if (out.len > 1) qsort(out.data, (size_t)out.len, sizeof(int64_t), ae_imap_cmp_key);
    return out;
}
static inline void ae_imap_release(ae_imap *m) {
    free(m->slots);
    free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static inline ae_imap ae_imap_take(ae_imap *m) {
    ae_imap out = *m;
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
    return out;
}
static inline void ae_imap_release_elem(void *p) { ae_imap_release((ae_imap *)p); }
static inline void ae_imap_copy_copy(void *dst, const void *src) {
    const ae_imap *from = src;
    ae_imap *to = dst;
    *to = ae_imap_new();
    for (int64_t i = 0; i < from->cap; i++) {
        if (from->states[i] != AE_MAP_FULL) continue;
        ae_imap_put(to, from->slots[i].key, from->slots[i].value);
    }
}


// ---- i64-keyed string-valued hash maps --------------------------------------
typedef struct { int64_t key; ae_str value; } ae_imaps_slot;
typedef struct {
    ae_imaps_slot *slots;
    unsigned char *states;
    int64_t cap;
    int64_t len;
    int64_t used;
} ae_imaps;
static inline ae_imaps ae_imaps_new(void) {
    ae_imaps m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
static inline int64_t ae_imaps_find(const ae_imaps *m, int64_t key) {
    if (m->cap == 0) return -1;
    int64_t at = ae_imap_slot_of(key, m->cap);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == AE_MAP_FULL && m->slots[at].key == key) return at;
        at = (at + 1) & (m->cap - 1);
    }
    return -1;
}
static inline void ae_imaps_grow(ae_imaps *m) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_trap("map too large");
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    ae_imaps_slot *slots = (ae_imaps_slot *)malloc((size_t)cap * sizeof(ae_imaps_slot));
    unsigned char *states = (unsigned char *)malloc((size_t)cap);
    if (!slots || !states) ae_trap("out of memory");
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        int64_t at = ae_imap_slot_of(m->slots[i].key, cap);
        while (states[at] == AE_MAP_FULL) at = (at + 1) & (cap - 1);
        slots[at] = m->slots[i];
        states[at] = AE_MAP_FULL;
    }
    free(m->slots);
    free(m->states);
    m->slots = slots;
    m->states = states;
    m->cap = cap;
    m->used = m->len;
}
static inline void ae_imaps_put(ae_imaps *m, int64_t key, ae_str value) {
    ae_imaps_grow(m);
    int64_t at = ae_imap_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (m->slots[at].key == key) {
            ae_str fresh = ae_str_alloc_copy(value.ptr, value.len);
            ae_str_release(&m->slots[at].value);
            m->slots[at].value = fresh;
            return;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used += 1;
    m->slots[at].key = key;
    m->slots[at].value = ae_str_alloc_copy(value.ptr, value.len);
    m->states[at] = AE_MAP_FULL;
    m->len += 1;
}
static inline bool ae_imaps_get_copy(const ae_imaps *m, int64_t key, ae_str *out) {
    const int64_t at = ae_imaps_find(m, key);
    if (at < 0) return false;
    *out = ae_str_alloc_copy(m->slots[at].value.ptr, m->slots[at].value.len);
    return true;
}
static inline bool ae_imaps_has(const ae_imaps *m, int64_t key) {
    return ae_imaps_find(m, key) >= 0;
}
static inline bool ae_imaps_remove(ae_imaps *m, int64_t key) {
    const int64_t at = ae_imaps_find(m, key);
    if (at < 0) return false;
    ae_str_release(&m->slots[at].value);
    m->states[at] = AE_MAP_DELETED;
    m->len -= 1;
    return true;
}
static inline int64_t ae_imaps_len(const ae_imaps *m) { return m->len; }
static inline ae_vec ae_imaps_keys(const ae_imaps *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(int64_t), NULL);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        ae_vec_push(&out, &m->slots[i].key);
    }
    if (out.len > 1) qsort(out.data, (size_t)out.len, sizeof(int64_t), ae_imap_cmp_key);
    return out;
}
static inline void ae_imaps_release(ae_imaps *m) {
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] == AE_MAP_FULL) ae_str_release(&m->slots[i].value);
    }
    free(m->slots);
    free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static inline ae_imaps ae_imaps_take(ae_imaps *m) {
    ae_imaps out = *m;
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
    return out;
}

// The i64-keyed f64 map is the i64-key table with IEEE-754 bits in the value
// slot; these wrappers are the names the pure backend's family dispatch uses.
typedef ae_imap ae_imapf;
static inline ae_imapf ae_imapf_new(void) { return ae_imap_new(); }
static inline void ae_imapf_put(ae_imapf *m, int64_t key, int64_t bits) { ae_imap_put(m, key, bits); }
static inline bool ae_imapf_lookup(const ae_imapf *m, int64_t key, int64_t *out) { return ae_imap_lookup(m, key, out); }
static inline double ae_imapf_inc_f64(ae_imapf *m, int64_t key, double delta) {
    int64_t bits = 0;
    double current = 0.0;
    if (ae_imap_lookup(m, key, &bits)) memcpy(&current, &bits, sizeof current);
    current += delta;
    memcpy(&bits, &current, sizeof bits);
    ae_imap_put(m, key, bits);
    return current;
}
static inline ae_vec ae_imapf_keys(const ae_imapf *m) { return ae_imap_keys(m); }
static inline ae_vec ae_imapf_values_f64(const ae_imapf *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(double), NULL);
    ae_vec keys = ae_imap_keys(m);
    for (int64_t i = 0; i < keys.len; i++) {
        int64_t bits = 0;
        double value = 0.0;
        const int64_t key = *(const int64_t *)ae_vec_at(&keys, i, 0, 0);
        if (ae_imap_lookup(m, key, &bits)) memcpy(&value, &bits, sizeof value);
        ae_vec_push(&out, &value);
    }
    ae_vec_release(&keys);
    return out;
}
static inline bool ae_imapf_has(const ae_imapf *m, int64_t key) { return ae_imap_has(m, key); }
static inline bool ae_imapf_remove(ae_imapf *m, int64_t key) { return ae_imap_remove(m, key); }
static inline int64_t ae_imapf_len(const ae_imapf *m) { return ae_imap_len(m); }
static inline void ae_imapf_release(ae_imapf *m) { ae_imap_release(m); }
static inline ae_imapf ae_imapf_take(ae_imapf *m) { return ae_imap_take(m); }
static inline void ae_imapf_release_elem(void *p) { ae_imapf_release((ae_imapf *)p); }
static inline void ae_imaps_release_elem(void *p) { ae_imaps_release((ae_imaps *)p); }
static inline void ae_imapf_copy_copy(void *dst, const void *src) { ae_imap_copy_copy(dst, src); }
static inline void ae_imaps_copy_copy(void *dst, const void *src) {
    const ae_imaps *from = src;
    ae_imaps *to = dst;
    *to = ae_imaps_new();
    for (int64_t i = 0; i < from->cap; i++) {
        if (from->states[i] != AE_MAP_FULL) continue;
        ae_imaps_put(to, from->slots[i].key, from->slots[i].value);
    }
}

static inline ae_vec ae_imap_values(const ae_imap *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(int64_t), NULL);
    ae_vec keys = ae_imap_keys(m);
    for (int64_t i = 0; i < keys.len; i++) {
        int64_t value = 0;
        const int64_t key = *(const int64_t *)ae_vec_at(&keys, i, 0, 0);
        (void)ae_imap_lookup(m, key, &value);
        ae_vec_push(&out, &value);
    }
    ae_vec_release(&keys);
    return out;
}
static inline ae_vec ae_imaps_values(const ae_imaps *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), ae_str_release_elem);
    ae_vec keys = ae_imaps_keys(m);
    for (int64_t i = 0; i < keys.len; i++) {
        ae_str value = {0};
        const int64_t key = *(const int64_t *)ae_vec_at(&keys, i, 0, 0);
        if (ae_imaps_get_copy(m, key, &value)) ae_vec_push(&out, &value);
    }
    ae_vec_release(&keys);
    return out;
}

// ---- Map values as vectors --------------------------------------------------
// values(m) walks the key set in byte order (matching keys()) and copies each
// value; a string value is an owned copy. The scalar map stores f64 values as
// bits, so the f64 accessor converts on the way out.
static inline ae_vec ae_map_values(const ae_map *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(int64_t), NULL);
    ae_vec keys = ae_map_keys(m);
    for (int64_t i = 0; i < keys.len; i++) {
        int64_t value = 0;
        const ae_str key = *(const ae_str *)ae_vec_at(&keys, i, 0, 0);
        (void)ae_map_lookup(m, key, &value);
        ae_vec_push(&out, &value);
    }
    ae_vec_release(&keys);
    return out;
}
static inline ae_vec ae_map_values_f64(const ae_map *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(double), NULL);
    ae_vec keys = ae_map_keys(m);
    for (int64_t i = 0; i < keys.len; i++) {
        int64_t bits = 0;
        double value = 0.0;
        const ae_str key = *(const ae_str *)ae_vec_at(&keys, i, 0, 0);
        if (ae_map_lookup(m, key, &bits)) memcpy(&value, &bits, sizeof value);
        ae_vec_push(&out, &value);
    }
    ae_vec_release(&keys);
    return out;
}
static inline ae_vec ae_maps_values(const ae_maps *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), ae_str_release_elem);
    ae_vec keys = ae_maps_keys(m);
    for (int64_t i = 0; i < keys.len; i++) {
        ae_str value = {0};
        const ae_str key = *(const ae_str *)ae_vec_at(&keys, i, 0, 0);
        if (ae_maps_get_copy(m, key, &value)) ae_vec_push(&out, &value);
    }
    ae_vec_release(&keys);
    return out;
}

// ---- Generic map: string or i64 keys, type-erased values -------------------
typedef struct {
    void *keys;
    unsigned char *values;
    unsigned char *states;
    int64_t cap;
    int64_t len;
    int64_t used;
    int64_t value_size;
    int key_i64;
    void (*drop_value)(void *);
    void (*copy_value)(void *dst, const void *src);
} ae_gmap;
static inline ae_gmap ae_gmap_new_ex(int64_t value_size, void (*drop_value)(void *), void (*copy_value)(void *, const void *), int key_i64) {
    ae_gmap m;
    m.keys = NULL;
    m.values = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    m.value_size = value_size > 0 ? value_size : 1;
    m.key_i64 = key_i64;
    m.drop_value = drop_value;
    m.copy_value = copy_value;
    return m;
}
static inline ae_gmap ae_gmap_new(int64_t value_size, void (*drop_value)(void *), void (*copy_value)(void *, const void *)) {
    return ae_gmap_new_ex(value_size, drop_value, copy_value, 0);
}
static inline ae_gmap ae_gmap_new_i64(int64_t value_size, void (*drop_value)(void *), void (*copy_value)(void *, const void *)) {
    return ae_gmap_new_ex(value_size, drop_value, copy_value, 1);
}
static inline ae_str *ae_gmap_skeys(ae_gmap *m) { return (ae_str *)m->keys; }
static inline const ae_str *ae_gmap_skeys_const(const ae_gmap *m) { return (const ae_str *)m->keys; }
static inline int64_t *ae_gmap_ikeys_mut(ae_gmap *m) { return (int64_t *)m->keys; }
static inline const int64_t *ae_gmap_ikeys_const(const ae_gmap *m) { return (const int64_t *)m->keys; }
static inline void *ae_gmap_slot_value(ae_gmap *m, int64_t at) {
    return m->values + (size_t)at * (size_t)m->value_size;
}
static inline const void *ae_gmap_slot_value_const(const ae_gmap *m, int64_t at) {
    return m->values + (size_t)at * (size_t)m->value_size;
}
static inline int64_t ae_gmap_find(const ae_gmap *m, ae_str key) {
    if (m->cap == 0) return -1;
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == tag && ae_str_eq(ae_gmap_skeys_const(m)[at], key)) return at;
        at = (at + 1) & mask;
    }
    return -1;
}
static inline int64_t ae_gmap_ifind(const ae_gmap *m, int64_t key) {
    if (m->cap == 0) return -1;
    const uint64_t h = ae_imap_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == tag && ae_gmap_ikeys_const(m)[at] == key) return at;
        at = (at + 1) & mask;
    }
    return -1;
}
static void ae_gmap_grow(ae_gmap *m) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_trap("map too large");
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    const size_t key_bytes = m->key_i64 ? sizeof(int64_t) : sizeof(ae_str);
    void *keys = malloc((size_t)cap * key_bytes);
    unsigned char *values = (unsigned char *)malloc((size_t)cap * (size_t)m->value_size);
    unsigned char *states = (unsigned char *)malloc((size_t)cap);
    if (!keys || !values || !states) ae_trap("out of memory");
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    const int64_t mask = cap - 1;
    for (int64_t i = 0; i < m->cap; i++) {
        if (!AE_MAP_IS_FULL(m->states[i])) continue;
        int64_t at;
        if (m->key_i64) {
            at = (int64_t)(ae_imap_hash(ae_gmap_ikeys_const(m)[i]) & (uint64_t)mask);
            while (AE_MAP_IS_FULL(states[at])) at = (at + 1) & mask;
            ((int64_t *)keys)[at] = ae_gmap_ikeys_const(m)[i];
        } else {
            at = (int64_t)(ae_map_hash(ae_gmap_skeys_const(m)[i]) & (uint64_t)mask);
            while (AE_MAP_IS_FULL(states[at])) at = (at + 1) & mask;
            ((ae_str *)keys)[at] = ae_gmap_skeys_const(m)[i];
        }
        memcpy(values + (size_t)at * (size_t)m->value_size, ae_gmap_slot_value_const(m, i), (size_t)m->value_size);
        states[at] = m->states[i];
    }
    free(m->keys);
    free(m->values);
    free(m->states);
    m->keys = keys;
    m->values = values;
    m->states = states;
    m->cap = cap;
    m->used = m->len;
}
static inline void ae_gmap_put(ae_gmap *m, ae_str key, const void *value) {
    if ((m->used + 1) * 2 >= m->cap) ae_gmap_grow(m);
    const uint64_t h = ae_map_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (state == tag && ae_str_eq(ae_gmap_skeys(m)[at], key)) {
            if (m->drop_value) m->drop_value(ae_gmap_slot_value(m, at));
            memcpy(ae_gmap_slot_value(m, at), value, (size_t)m->value_size);
            return;
        }
        at = (at + 1) & mask;
    }
    if (reuse >= 0) at = reuse;
    else m->used = m->used + 1;
    ae_gmap_skeys(m)[at] = ae_str_clone(key);
    memcpy(ae_gmap_slot_value(m, at), value, (size_t)m->value_size);
    m->states[at] = tag;
    m->len = m->len + 1;
}
static inline void ae_gmap_iput(ae_gmap *m, int64_t key, const void *value) {
    if ((m->used + 1) * 2 >= m->cap) ae_gmap_grow(m);
    const uint64_t h = ae_imap_hash(key);
    const unsigned char tag = AE_MAP_TAG(h);
    const int64_t mask = m->cap - 1;
    int64_t at = (int64_t)(h & (uint64_t)mask);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (state == tag && ae_gmap_ikeys_mut(m)[at] == key) {
            if (m->drop_value) m->drop_value(ae_gmap_slot_value(m, at));
            memcpy(ae_gmap_slot_value(m, at), value, (size_t)m->value_size);
            return;
        }
        at = (at + 1) & mask;
    }
    if (reuse >= 0) at = reuse;
    else m->used = m->used + 1;
    ae_gmap_ikeys_mut(m)[at] = key;
    memcpy(ae_gmap_slot_value(m, at), value, (size_t)m->value_size);
    m->states[at] = tag;
    m->len = m->len + 1;
}
static inline bool ae_gmap_get_copy(const ae_gmap *m, ae_str key, void *out) {
    const int64_t at = ae_gmap_find(m, key);
    if (at < 0) return false;
    if (m->copy_value) m->copy_value(out, ae_gmap_slot_value_const(m, at));
    else memcpy(out, ae_gmap_slot_value_const(m, at), (size_t)m->value_size);
    return true;
}
static inline bool ae_gmap_iget_copy(const ae_gmap *m, int64_t key, void *out) {
    const int64_t at = ae_gmap_ifind(m, key);
    if (at < 0) return false;
    if (m->copy_value) m->copy_value(out, ae_gmap_slot_value_const(m, at));
    else memcpy(out, ae_gmap_slot_value_const(m, at), (size_t)m->value_size);
    return true;
}
static inline bool ae_gmap_has(const ae_gmap *m, ae_str key) {
    return ae_gmap_find(m, key) >= 0;
}
static inline bool ae_gmap_ihas(const ae_gmap *m, int64_t key) {
    return ae_gmap_ifind(m, key) >= 0;
}
static inline bool ae_gmap_remove(ae_gmap *m, ae_str key) {
    const int64_t at = ae_gmap_find(m, key);
    if (at < 0) return false;
    ae_str_release(&ae_gmap_skeys(m)[at]);
    if (m->drop_value) m->drop_value((void *)ae_gmap_slot_value_const(m, at));
    m->states[at] = AE_MAP_DELETED;
    m->len = m->len - 1;
    return true;
}
static inline bool ae_gmap_iremove(ae_gmap *m, int64_t key) {
    const int64_t at = ae_gmap_ifind(m, key);
    if (at < 0) return false;
    if (m->drop_value) m->drop_value((void *)ae_gmap_slot_value_const(m, at));
    m->states[at] = AE_MAP_DELETED;
    m->len = m->len - 1;
    return true;
}
static inline int64_t ae_gmap_len(const ae_gmap *m) { return m->len; }
static inline ae_vec ae_gmap_keys(const ae_gmap *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(ae_str), ae_str_release_elem);
    for (int64_t i = 0; i < m->cap; i++) {
        if (!AE_MAP_IS_FULL(m->states[i])) continue;
        ae_str key = ae_str_clone(ae_gmap_skeys_const(m)[i]);
        ae_vec_push(&out, &key);
    }
    if (out.len > 1) qsort(out.data, (size_t)out.len, sizeof(ae_str), ae_map_cmp_key);
    return out;
}
static inline ae_vec ae_gmap_ikeys(const ae_gmap *m) {
    ae_vec out = ae_vec_new((int64_t)sizeof(int64_t), NULL);
    for (int64_t i = 0; i < m->cap; i++) {
        if (!AE_MAP_IS_FULL(m->states[i])) continue;
        int64_t key = ae_gmap_ikeys_const(m)[i];
        ae_vec_push(&out, &key);
    }
    if (out.len > 1) qsort(out.data, (size_t)out.len, sizeof(int64_t), ae_imap_cmp_key);
    return out;
}
static inline ae_vec ae_gmap_values(const ae_gmap *m) {
    ae_vec keys = m->key_i64 ? ae_gmap_ikeys(m) : ae_gmap_keys(m);
    ae_vec out = ae_vec_new(m->value_size, m->drop_value);
    for (int64_t i = 0; i < keys.len; i++) {
        unsigned char *slot = (unsigned char *)malloc((size_t)m->value_size);
        if (!slot) ae_trap("out of memory");
        memset(slot, 0, (size_t)m->value_size);
        if (m->key_i64) {
            int64_t key = *(const int64_t *)ae_vec_at(&keys, i, 0, 0);
            (void)ae_gmap_iget_copy(m, key, slot);
        } else {
            const ae_str key = *(const ae_str *)ae_vec_at(&keys, i, 0, 0);
            (void)ae_gmap_get_copy(m, key, slot);
        }
        ae_vec_push(&out, slot);
        free(slot);
    }
    ae_vec_release(&keys);
    return out;
}
static inline void ae_gmap_release(ae_gmap *m) {
    for (int64_t i = 0; i < m->cap; i++) {
        if (!AE_MAP_IS_FULL(m->states[i])) continue;
        if (!m->key_i64) ae_str_release(&ae_gmap_skeys(m)[i]);
        if (m->drop_value) m->drop_value(ae_gmap_slot_value(m, i));
    }
    free(m->keys);
    free(m->values);
    free(m->states);
    m->keys = NULL;
    m->values = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static inline ae_gmap ae_gmap_take(ae_gmap *m) {
    ae_gmap out = *m;
    m->keys = NULL;
    m->values = NULL;
    m->states = NULL;
    m->cap = -1;
    m->len = 0;
    m->used = 0;
    return out;
}
static inline void ae_gmap_release_elem(void *p) { ae_gmap_release((ae_gmap *)p); }
static inline void ae_gmap_copy_copy(void *dst, const void *src) {
    const ae_gmap *from = src;
    ae_gmap *to = dst;
    *to = ae_gmap_new_ex(from->value_size, from->drop_value, from->copy_value, from->key_i64);
    for (int64_t i = 0; i < from->cap; i++) {
        if (!AE_MAP_IS_FULL(from->states[i])) continue;
        unsigned char *slot = (unsigned char *)malloc((size_t)from->value_size);
        if (!slot) ae_trap("out of memory");
        memset(slot, 0, (size_t)from->value_size);
        if (from->copy_value) from->copy_value(slot, ae_gmap_slot_value_const(from, i));
        else memcpy(slot, ae_gmap_slot_value_const(from, i), (size_t)from->value_size);
        if (from->key_i64) ae_gmap_iput(to, ae_gmap_ikeys_const(from)[i], slot);
        else ae_gmap_put(to, ae_gmap_skeys_const(from)[i], slot);
        free(slot);
    }
}

// ---- Native TCP (M4.4 first rung) -------------------------------------------
// The same blocking IPv4 TCP layer as the legacy runtime: loopback listeners,
// ephemeral ports, dotted-quad / "localhost" hosts, and ws2_32 loaded by name
// unit: ae_net_tcp_socket ae_net_tcp_addr ae_net_tcp_lib ae_net_tcp_started
#ifdef _WIN32
extern __declspec(dllimport) void * __stdcall LoadLibraryW(const wchar_t *name);
extern __declspec(dllimport) void * __stdcall GetProcAddress(void *module, const char *name);
typedef uintptr_t ae_net_tcp_socket;
#define AE_NET_TCP_BAD ((uintptr_t)~(uintptr_t)0)
typedef struct { int16_t family; uint16_t port; uint32_t addr; char zero[8]; } ae_net_tcp_addr;
static void *ae_net_tcp_lib = NULL;
static int ae_net_tcp_started = 0;
static int (__stdcall *ae_net_tcp_wsa_startup)(uint16_t, void *) = NULL;
static ae_net_tcp_socket (__stdcall *ae_net_tcp_os_socket_fn)(int, int, int) = NULL;
static int (__stdcall *ae_net_tcp_os_setsockopt_fn)(ae_net_tcp_socket, int, int, const void *, int) = NULL;
static int (__stdcall *ae_net_tcp_os_bind_fn)(ae_net_tcp_socket, const void *, int) = NULL;
static int (__stdcall *ae_net_tcp_os_listen_fn)(ae_net_tcp_socket, int) = NULL;
static ae_net_tcp_socket (__stdcall *ae_net_tcp_os_accept_fn)(ae_net_tcp_socket, void *, int *) = NULL;
static int (__stdcall *ae_net_tcp_os_connect_fn)(ae_net_tcp_socket, const void *, int) = NULL;
static int (__stdcall *ae_net_tcp_os_send_fn)(ae_net_tcp_socket, const char *, int, int) = NULL;
static int (__stdcall *ae_net_tcp_os_recv_fn)(ae_net_tcp_socket, char *, int, int) = NULL;
static int (__stdcall *ae_net_tcp_os_close_fn)(ae_net_tcp_socket) = NULL;
static int (__stdcall *ae_net_tcp_os_name_fn)(ae_net_tcp_socket, void *, int *) = NULL;
static int (__stdcall *ae_net_tcp_os_shutdown_fn)(ae_net_tcp_socket, int) = NULL;
static int (__stdcall *ae_net_tcp_os_sendto_fn)(ae_net_tcp_socket, const char *, int, int, const void *, int) = NULL;
static int (__stdcall *ae_net_tcp_os_recvfrom_fn)(ae_net_tcp_socket, char *, int, int, void *, int *) = NULL;
typedef struct { char *h_name; char **h_aliases; int16_t h_addrtype; int16_t h_length; char **h_addr_list; } ae_net_hostent;
static ae_net_hostent *(__stdcall *ae_net_tcp_os_gethostbyname_fn)(const char *) = NULL;
static int (__stdcall *ae_net_tcp_os_ioctl_fn)(ae_net_tcp_socket, long, unsigned long *) = NULL;
static int (__stdcall *ae_net_tcp_os_select_fn)(int, void *, void *, void *, const void *) = NULL;
static int (__stdcall *ae_net_tcp_last_error_fn)(void) = NULL;
#else
#include <sys/socket.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <sys/time.h>
#include <netdb.h>
#include <unistd.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <sys/ioctl.h>
#include <sys/epoll.h>
// glibc hides the reentrant resolver behind feature macros under -std=c11;
// the prototype below is the documented one, so the call stays prototyped.
extern int gethostbyname_r(const char *name, struct hostent *ret, char *buf, size_t buflen, struct hostent **result, int *h_errnop);
typedef int ae_net_tcp_socket;
#define AE_NET_TCP_BAD (-1)
typedef struct sockaddr_in ae_net_tcp_addr;
#endif
// unit: -
static _Noreturn void ae_net_tcp_fail(const char *what, long code, size_t line, size_t column) {
    char message[160];
    const int length = snprintf(message, sizeof message, "%s failed (status %ld)", what, code);
    if (length < 0) ae_fail_at(what, line, column);
    ae_fail_at(message, line, column);
}
static void ae_net_tcp_startup(size_t line, size_t column) {
    (void)line; (void)column;
#ifdef _WIN32
    if (ae_net_tcp_started) return;
    ae_net_tcp_lib = LoadLibraryW(L"ws2_32.dll");
    if (!ae_net_tcp_lib) ae_fail_at("tcp: ws2_32.dll unavailable", line, column);
#define AE_NET_RESOLVE(fn, name) do { *(void **)(&ae_net_tcp_##fn) = GetProcAddress(ae_net_tcp_lib, name); if (!ae_net_tcp_##fn) ae_fail_at("tcp: ws2_32.dll is missing " name, line, column); } while (0)
    AE_NET_RESOLVE(wsa_startup, "WSAStartup");
    AE_NET_RESOLVE(os_socket_fn, "socket");
    AE_NET_RESOLVE(os_setsockopt_fn, "setsockopt");
    AE_NET_RESOLVE(os_bind_fn, "bind");
    AE_NET_RESOLVE(os_listen_fn, "listen");
    AE_NET_RESOLVE(os_accept_fn, "accept");
    AE_NET_RESOLVE(os_connect_fn, "connect");
    AE_NET_RESOLVE(os_send_fn, "send");
    AE_NET_RESOLVE(os_recv_fn, "recv");
    AE_NET_RESOLVE(os_close_fn, "closesocket");
    AE_NET_RESOLVE(os_name_fn, "getsockname");
    AE_NET_RESOLVE(os_shutdown_fn, "shutdown");
    AE_NET_RESOLVE(os_sendto_fn, "sendto");
    AE_NET_RESOLVE(os_recvfrom_fn, "recvfrom");
    AE_NET_RESOLVE(os_gethostbyname_fn, "gethostbyname");
    AE_NET_RESOLVE(os_ioctl_fn, "ioctlsocket");
    AE_NET_RESOLVE(os_select_fn, "select");
    AE_NET_RESOLVE(last_error_fn, "WSAGetLastError");
#undef AE_NET_RESOLVE
    unsigned char wsa_data[512];
    memset(wsa_data, 0, sizeof wsa_data);
    if (ae_net_tcp_wsa_startup(0x0202, wsa_data) != 0) ae_fail_at("tcp: WSAStartup failed", line, column);
    ae_net_tcp_started = 1;
#endif
}
static long ae_net_tcp_last_error(void) {
#ifdef _WIN32
    return ae_net_tcp_last_error_fn ? (long)ae_net_tcp_last_error_fn() : 0;
#else
    return (long)errno;
#endif
}
static ae_net_tcp_socket ae_net_tcp_os_socket_kind(int kind, size_t line, size_t column) {
    ae_net_tcp_startup(line, column);
#ifdef _WIN32
    return ae_net_tcp_os_socket_fn(2, kind, 0);
#else
    return socket(AF_INET, kind, 0);
#endif
}
static ae_net_tcp_socket ae_net_tcp_os_socket(size_t line, size_t column) {
    return ae_net_tcp_os_socket_kind(1, line, column);
}
static int ae_net_tcp_os_bind(ae_net_tcp_socket fd, uint32_t addr_host_order, uint16_t port) {
    ae_net_tcp_addr address;
    memset(&address, 0, sizeof address);
#ifdef _WIN32
    address.family = 2;
    address.port = (uint16_t)((port >> 8) | (port << 8));
    address.addr = (uint32_t)(((addr_host_order & 0x000000ffu) << 24) | ((addr_host_order & 0x0000ff00u) << 8) | ((addr_host_order & 0x00ff0000u) >> 8) | ((addr_host_order & 0xff000000u) >> 24));
    return ae_net_tcp_os_bind_fn(fd, &address, (int)sizeof address);
#else
    address.sin_family = AF_INET;
    address.sin_port = htons(port);
    address.sin_addr.s_addr = htonl(addr_host_order);
    return bind(fd, (const struct sockaddr *)&address, sizeof address);
#endif
}
static int ae_net_tcp_os_reuse(ae_net_tcp_socket fd) {
#ifdef _WIN32
    int one = 1;
    return ae_net_tcp_os_setsockopt_fn(fd, 0xffff, 0x0004, &one, (int)sizeof one);
#else
    int one = 1;
    return setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
#endif
}
static int ae_net_tcp_os_listen(ae_net_tcp_socket fd) {
#ifdef _WIN32
    return ae_net_tcp_os_listen_fn(fd, 16);
#else
    return listen(fd, 16);
#endif
}
static ae_net_tcp_socket ae_net_tcp_os_accept(ae_net_tcp_socket fd) {
#ifdef _WIN32
    return ae_net_tcp_os_accept_fn(fd, NULL, NULL);
#else
    return accept(fd, NULL, NULL);
#endif
}
static int ae_net_tcp_os_connect(ae_net_tcp_socket fd, uint32_t addr_host_order, uint16_t port) {
    ae_net_tcp_addr address;
    memset(&address, 0, sizeof address);
#ifdef _WIN32
    address.family = 2;
    address.port = (uint16_t)((port >> 8) | (port << 8));
    address.addr = (uint32_t)(((addr_host_order & 0x000000ffu) << 24) | ((addr_host_order & 0x0000ff00u) << 8) | ((addr_host_order & 0x00ff0000u) >> 8) | ((addr_host_order & 0xff000000u) >> 24));
    return ae_net_tcp_os_connect_fn(fd, &address, (int)sizeof address);
#else
    address.sin_family = AF_INET;
    address.sin_port = htons(port);
    address.sin_addr.s_addr = htonl(addr_host_order);
    return connect(fd, (const struct sockaddr *)&address, sizeof address);
#endif
}
static int64_t ae_net_tcp_os_send(ae_net_tcp_socket fd, const char *data, int64_t length) {
#ifdef _WIN32
    return (int64_t)ae_net_tcp_os_send_fn(fd, data, (int)length, 0);
#else
    return (int64_t)send(fd, data, (size_t)length, 0);
#endif
}
static int64_t ae_net_tcp_os_recv(ae_net_tcp_socket fd, char *data, int64_t length) {
#ifdef _WIN32
    return (int64_t)ae_net_tcp_os_recv_fn(fd, data, (int)length, 0);
#else
    return (int64_t)recv(fd, data, (size_t)length, 0);
#endif
}
static int ae_net_tcp_os_close(ae_net_tcp_socket fd) {
#ifdef _WIN32
    return ae_net_tcp_os_close_fn(fd);
#else
    return close(fd);
#endif
}
static uint16_t ae_net_tcp_os_port(ae_net_tcp_socket fd) {
    ae_net_tcp_addr address;
    memset(&address, 0, sizeof address);
#ifdef _WIN32
    int length = (int)sizeof address;
    if (ae_net_tcp_os_name_fn(fd, &address, &length) != 0) return 0;
    return (uint16_t)(((address.port & 0x00ffu) << 8) | ((address.port & 0xff00u) >> 8));
#else
    socklen_t length = sizeof address;
    if (getsockname(fd, (struct sockaddr *)&address, &length) != 0) return 0;
    return ntohs(address.sin_port);
#endif
}
static uint32_t ae_net_tcp_resolve_host(ae_str host, size_t line, size_t column) {
    if (host.len == 9 && memcmp(host.ptr, "localhost", 9) == 0) return 0x7f000001u;
    bool numeric = host.len > 0;
    for (int64_t at = 0; at < host.len && numeric; at++) {
        const char character = host.ptr[at];
        if (!((character >= '0' && character <= '9') || character == '.')) numeric = false;
    }
    if (numeric) {
        uint32_t parts[4] = { 0, 0, 0, 0 };
        int64_t index = 0;
        for (int64_t at = 0; at < host.len; at++) {
            const char character = host.ptr[at];
            if (character == '.') {
                index++;
                if (index > 3) ae_fail_at("host must be a dotted-quad IPv4 address or a resolvable name", line, column);
            } else {
                parts[index] = parts[index] * 10 + (uint32_t)(character - '0');
                if (parts[index] > 255) ae_fail_at("IPv4 octet out of range", line, column);
            }
        }
        if (index != 3) ae_fail_at("host must be a dotted-quad IPv4 address or a resolvable name", line, column);
        return (parts[0] << 24) | (parts[1] << 16) | (parts[2] << 8) | parts[3];
    }
    char name[256];
    if (host.len < 0 || host.len >= (int64_t)sizeof name) ae_fail_at("host name is too long", line, column);
    memcpy(name, host.ptr, (size_t)host.len);
    name[host.len] = 0;
    ae_net_tcp_startup(line, column);
    const unsigned char *raw = NULL;
#ifdef _WIN32
    const ae_net_hostent *entry = ae_net_tcp_os_gethostbyname_fn(name);
    if (entry && entry->h_length == 4 && entry->h_addr_list && entry->h_addr_list[0]) raw = (const unsigned char *)entry->h_addr_list[0];
#else
    struct hostent storage;
    struct hostent *entry = NULL;
    char scratch[1024];
    int herr = 0;
    if (gethostbyname_r(name, &storage, scratch, sizeof scratch, &entry, &herr) == 0
        && entry && entry->h_length == 4 && entry->h_addr_list && entry->h_addr_list[0]) {
        raw = (const unsigned char *)entry->h_addr_list[0];
    }
#endif
    if (!raw) {
        char message[300];
        const int length = snprintf(message, sizeof message, "cannot resolve host '%.*s'", (int)(host.len < 200 ? host.len : 200), host.ptr);
        if (length < 0) ae_fail_at("cannot resolve host", line, column);
        ae_fail_at(message, line, column);
    }
    return ((uint32_t)raw[0] << 24) | ((uint32_t)raw[1] << 16) | ((uint32_t)raw[2] << 8) | raw[3];
}
static inline int64_t ae_net_tcp_listen(int64_t port, size_t line, size_t column) {
    if (port < 0 || port > 65535) ae_fail_at("tcp_listen expects a port in 0..65535", line, column);
    const ae_net_tcp_socket fd = ae_net_tcp_os_socket(line, column);
    if (fd == AE_NET_TCP_BAD) ae_net_tcp_fail("tcp_listen", ae_net_tcp_last_error(), line, column);
    if (ae_net_tcp_os_reuse(fd) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("tcp_listen", ae_net_tcp_last_error(), line, column); }
    if (ae_net_tcp_os_bind(fd, 0x7f000001u, (uint16_t)port) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("tcp_listen bind", ae_net_tcp_last_error(), line, column); }
    if (ae_net_tcp_os_listen(fd) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("tcp_listen", ae_net_tcp_last_error(), line, column); }
    return (int64_t)fd;
}
static inline int64_t ae_net_tcp_accept(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_accept on a closed handle", line, column);
    const ae_net_tcp_socket fd = ae_net_tcp_os_accept((ae_net_tcp_socket)(intptr_t)handle);
    if (fd == AE_NET_TCP_BAD) ae_net_tcp_fail("tcp_accept", ae_net_tcp_last_error(), line, column);
    return (int64_t)fd;
}
static inline int64_t ae_net_tcp_connect(ae_str host, int64_t port, size_t line, size_t column) {
    if (port < 1 || port > 65535) ae_fail_at("tcp_connect expects a port in 1..65535", line, column);
    const uint32_t addr = ae_net_tcp_resolve_host(host, line, column);
    const ae_net_tcp_socket fd = ae_net_tcp_os_socket(line, column);
    if (fd == AE_NET_TCP_BAD) ae_net_tcp_fail("tcp_connect", ae_net_tcp_last_error(), line, column);
    if (ae_net_tcp_os_connect(fd, addr, (uint16_t)port) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("tcp_connect", ae_net_tcp_last_error(), line, column); }
    return (int64_t)fd;
}
static inline int64_t ae_net_tcp_send(int64_t handle, ae_str data, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_send on a closed handle", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    int64_t sent = 0;
    while (sent < data.len) {
        int64_t chunk = data.len - sent;
        if (chunk > 0x7fffffff) chunk = 0x7fffffff;
        const int64_t written = ae_net_tcp_os_send(fd, data.ptr + sent, chunk);
        if (written <= 0) ae_net_tcp_fail("tcp_send", ae_net_tcp_last_error(), line, column);
        sent += written;
    }
    return sent;
}
static inline ae_str ae_net_tcp_recv(int64_t handle, int64_t limit, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_recv on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail_at("tcp_recv expects a limit in 1..1048576", line, column);
    char *buffer = (char *)malloc((size_t)limit + 1);
    if (!buffer) ae_trap("out of memory");
    const int64_t got = ae_net_tcp_os_recv((ae_net_tcp_socket)(intptr_t)handle, buffer, limit);
    if (got < 0) { free(buffer); ae_net_tcp_fail("tcp_recv", ae_net_tcp_last_error(), line, column); }
    buffer[got] = 0;
    return ae_str_from_parts(buffer, got, true);
}
static inline ae_str ae_net_tcp_recv_exact(int64_t handle, int64_t want, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_recv_exact on a closed handle", line, column);
    if (want < 1 || want > 1048576) ae_fail_at("tcp_recv_exact expects a limit in 1..1048576", line, column);
    char *buffer = (char *)malloc((size_t)want + 1);
    if (!buffer) ae_trap("out of memory");
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    int64_t got = 0;
    while (got < want) {
        const int64_t n = ae_net_tcp_os_recv(fd, buffer + got, want - got);
        if (n < 0) { free(buffer); ae_net_tcp_fail("tcp_recv_exact", ae_net_tcp_last_error(), line, column); }
        if (n == 0) break;
        got += n;
    }
    buffer[got] = 0;
    return ae_str_from_parts(buffer, got, true);
}
static inline void ae_net_tcp_os_timeout(ae_net_tcp_socket fd, int64_t ms) {
#ifdef _WIN32
    unsigned long timeout_ms = (unsigned long)ms;
    (void)ae_net_tcp_os_setsockopt_fn(fd, 0xffff, 0x1006, &timeout_ms, (int)sizeof timeout_ms);
#else
    struct timeval tv;
    tv.tv_sec = (time_t)(ms / 1000);
    tv.tv_usec = (suseconds_t)((ms % 1000) * 1000);
    (void)setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
#endif
}
static inline bool ae_net_tcp_os_timed_out(long code) {
#ifdef _WIN32
    return code == 10060 || code == 10035;
#else
    return code == EAGAIN || code == EWOULDBLOCK;
#endif
}
static inline int ae_net_tcp_os_set_nonblocking(ae_net_tcp_socket fd, bool on) {
#ifdef _WIN32
    unsigned long mode = on ? 1UL : 0UL;
    return ae_net_tcp_os_ioctl_fn(fd, 0x8004667eL, &mode);
#else
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0) return -1;
    if (on) flags |= O_NONBLOCK; else flags &= ~O_NONBLOCK;
    return fcntl(fd, F_SETFL, flags);
#endif
}
static inline int ae_net_tcp_os_wait_read(ae_net_tcp_socket fd, int64_t ms, size_t line, size_t column) {
#ifdef _WIN32
    struct { unsigned count; ae_net_tcp_socket fd[1]; } set;
    set.count = 1;
    set.fd[0] = fd;
    struct { long seconds; long micros; } tv;
    tv.seconds = (long)(ms / 1000);
    tv.micros = (long)((ms % 1000) * 1000);
    (void)line; (void)column;
    return ae_net_tcp_os_select_fn(0, &set, NULL, NULL, &tv);
#else
    // M4.4.02: the Linux readiness path is a real epoll event loop, not a
    // one-shot poll. Each wait creates its own epoll instance, arms interest
    // with EPOLL_CTL_ADD under the level-triggered EPOLLIN flag, and waits
    // with epoll_wait; the instance is closed on every return path, so a
    // thread that waits holds no process-lifetime descriptor. A drain loop
    // (wait -> try_recv until "would block" -> wait again) keeps receiving:
    // the next wait arms fresh interest, and a would-block round does not
    // consume the next socket's readiness.
    const int epfd = epoll_create1(0);
    if (epfd < 0) ae_net_tcp_fail("tcp_wait_read", errno, line, column);
    struct epoll_event event;
    memset(&event, 0, sizeof event);
    event.events = EPOLLIN; /* level-triggered: readable while data remains */
    event.data.fd = fd;
    if (epoll_ctl(epfd, EPOLL_CTL_ADD, fd, &event) != 0) {
        const int code = errno;
        (void)close(epfd);
        ae_net_tcp_fail("tcp_wait_read", code, line, column);
    }
    // Only this fd's readiness counts: other sockets registered by the same
    // thread may be ready at the same time, and reporting their readiness
    // as this socket's would let a drain loop read would-block and spin.
    // Keep waiting until this fd is ready or the budget expires; foreign
    // ready events stay queued for their owners.
    int outcome = 0;
    struct timespec start = { 0, 0 };
    (void)timespec_get(&start, TIME_UTC);
    for (;;) {
        struct timespec now = start;
        (void)timespec_get(&now, TIME_UTC);
        int64_t elapsed = (int64_t)(now.tv_sec - start.tv_sec) * 1000 + (now.tv_nsec - start.tv_nsec) / 1000000;
        int64_t remaining = ms - elapsed;
        if (remaining < 0) remaining = 0;
        struct epoll_event ready[8];
        const int n = epoll_wait(epfd, ready, 8, (int)remaining);
        if (n < 0) {
            if (errno == EINTR) continue;
            const int code = errno;
            (void)close(epfd);
            ae_net_tcp_fail("tcp_wait_read", code, line, column);
        }
        if (n == 0) break;
        int matched = 0;
        for (int at = 0; at < n; at++) {
            if (ready[at].data.fd == fd) { matched = 1; break; }
        }
        if (matched) { outcome = 1; break; }
        if (remaining == 0) break;
    }
    (void)close(epfd);
    return outcome;
#endif
}
static inline bool ae_net_tcp_accept_timeout(int64_t handle, int64_t ms, int64_t *out, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_accept_timeout on a closed handle", line, column);
    if (ms < 1 || ms > 3600000) ae_fail_at("tcp_accept_timeout expects a deadline in 1..3600000 ms", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    const int ready = ae_net_tcp_os_wait_read(fd, ms, line, column);
    if (ready < 0) ae_net_tcp_fail("tcp_accept_timeout", ae_net_tcp_last_error(), line, column);
    if (ready == 0) return false;
    const ae_net_tcp_socket conn = ae_net_tcp_os_accept(fd);
    if (conn == AE_NET_TCP_BAD) ae_net_tcp_fail("tcp_accept_timeout", ae_net_tcp_last_error(), line, column);
    *out = (int64_t)conn;
    return true;
}
static inline int64_t ae_net_tcp_set_nonblocking(int64_t handle, bool on, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_set_nonblocking on a closed handle", line, column);
    if (ae_net_tcp_os_set_nonblocking((ae_net_tcp_socket)(intptr_t)handle, on) != 0) {
        ae_net_tcp_fail("tcp_set_nonblocking", ae_net_tcp_last_error(), line, column);
    }
    return 0;
}
static inline bool ae_net_tcp_wait_read(int64_t handle, int64_t ms, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_wait_read on a closed handle", line, column);
    if (ms < 0 || ms > 3600000) ae_fail_at("tcp_wait_read expects a budget in 0..3600000 ms", line, column);
    const int ready = ae_net_tcp_os_wait_read((ae_net_tcp_socket)(intptr_t)handle, ms, line, column);
    if (ready < 0) ae_net_tcp_fail("tcp_wait_read", ae_net_tcp_last_error(), line, column);
    return ready > 0;
}
static inline ae_read_result ae_net_tcp_try_recv(int64_t handle, int64_t limit, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_try_recv on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail_at("tcp_try_recv expects a limit in 1..1048576", line, column);
    char *buffer = (char *)malloc((size_t)limit + 1);
    if (!buffer) ae_trap("out of memory");
    const int64_t got = ae_net_tcp_os_recv((ae_net_tcp_socket)(intptr_t)handle, buffer, limit);
    ae_read_result out;
    out.status = 1;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
    if (got < 0) {
        const long code = ae_net_tcp_last_error();
        free(buffer);
        if (ae_net_tcp_os_timed_out(code)) {
            out.error = ae_str_from_parts("would block", 11, false);
            return out;
        }
        ae_net_tcp_fail("tcp_try_recv", code, line, column);
    }
    buffer[got] = 0;
    out.status = 0;
    out.text = ae_str_from_parts(buffer, got, true);
    return out;
}
static inline ae_read_result ae_net_tcp_recv_timeout(int64_t handle, int64_t limit, int64_t ms, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_recv_timeout on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail_at("tcp_recv_timeout expects a limit in 1..1048576", line, column);
    if (ms < 1 || ms > 3600000) ae_fail_at("tcp_recv_timeout expects a deadline in 1..3600000 ms", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    ae_net_tcp_os_timeout(fd, ms);
    char *buffer = (char *)malloc((size_t)limit + 1);
    if (!buffer) ae_trap("out of memory");
    const int64_t got = ae_net_tcp_os_recv(fd, buffer, limit);
    const long code = got < 0 ? ae_net_tcp_last_error() : 0;
    ae_net_tcp_os_timeout(fd, 0);
    ae_read_result out;
    out.status = 1;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
    if (got < 0) {
        free(buffer);
        if (ae_net_tcp_os_timed_out(code)) {
            out.error = ae_str_from_parts("timed out", 9, false);
            return out;
        }
        ae_net_tcp_fail("tcp_recv_timeout", code, line, column);
    }
    buffer[got] = 0;
    out.status = 0;
    out.text = ae_str_from_parts(buffer, got, true);
    return out;
}
static inline int ae_net_tcp_os_shutdown_write(ae_net_tcp_socket fd) {
#ifdef _WIN32
    return ae_net_tcp_os_shutdown_fn(fd, 1);
#else
    return shutdown(fd, SHUT_WR);
#endif
}
static inline int64_t ae_net_tcp_shutdown_write(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_shutdown_write on a closed handle", line, column);
    if (ae_net_tcp_os_shutdown_write((ae_net_tcp_socket)(intptr_t)handle) != 0) {
        ae_net_tcp_fail("tcp_shutdown_write", ae_net_tcp_last_error(), line, column);
    }
    return 0;
}
static inline int64_t ae_net_tcp_close(int64_t handle, size_t line, size_t column) {
    if (handle == 0) return 0;
    if (ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)handle) != 0) {
        ae_net_tcp_fail("tcp_close", ae_net_tcp_last_error(), line, column);
    }
    return 0;
}
static inline int64_t ae_net_tcp_port(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_port on a closed handle", line, column);
    const uint16_t port = ae_net_tcp_os_port((ae_net_tcp_socket)(intptr_t)handle);
    if (port == 0) ae_net_tcp_fail("tcp_port", ae_net_tcp_last_error(), line, column);
    return (int64_t)port;
}
// Bytes already readable in the socket's receive queue (FIONREAD). This is
// the language-visible half of the M4.4.07 backpressure bound: a slow reader
// can ask how much is queued before draining, and the answer returns to zero
// once the queue is drained.
static inline int64_t ae_net_tcp_recv_queued(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("tcp_recv_queued on a closed handle", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
#ifdef _WIN32
    unsigned long available = 0;
    if (ae_net_tcp_os_ioctl_fn(fd, 0x4004667fL /* FIONREAD */, &available) != 0) {
        ae_net_tcp_fail("tcp_recv_queued", ae_net_tcp_last_error(), line, column);
    }
    return (int64_t)available;
#else
    int available = 0;
    if (ioctl(fd, FIONREAD, &available) != 0) {
        ae_net_tcp_fail("tcp_recv_queued", errno, line, column);
    }
    return (int64_t)available;
#endif
}
// TLS client sessions. Linux loads OpenSSL at run time (no link flag);
// Windows loads SChannel from secur32.dll. A missing provider fails closed.
typedef struct ae_tls_slot {
    void *ssl;
    void *ctx;
    int fd;
    int used;
#ifdef _WIN32
    // SChannel handles are two pointer-sized words; uintptr_t keeps the
    // storage aligned for the casts the SSPI calls take.
    uintptr_t cred[2];
    uintptr_t ctxt[2];
    int have_cred;
    int have_ctxt;
    unsigned long header_size;
    unsigned long trailer_size;
    unsigned long max_message;
    unsigned char *in;
    unsigned long in_len;
    unsigned long in_cap;
    unsigned char *pending;
    unsigned long pending_len;
    unsigned long pending_pos;
    unsigned long pending_cap;
#endif
} ae_tls_slot;

#define AE_TLS_MAX_SLOTS 64
#if defined(__GNUC__) || defined(__clang__)
#define AE_TLS_UNUSED __attribute__((unused))
#else
#define AE_TLS_UNUSED
#endif
static ae_tls_slot ae_tls_slots[AE_TLS_MAX_SLOTS] AE_TLS_UNUSED;

#ifndef _WIN32
#include <dlfcn.h>

typedef struct ae_tls_api {
    void *ssl_lib;
    void *crypto_lib;
    void *(*tls_client_method)(void);
    void *(*ssl_ctx_new)(void *);
    void (*ssl_ctx_free)(void *);
    int (*ssl_ctx_set_default_verify_paths)(void *);
    void (*ssl_ctx_set_verify)(void *, int, void *);
    void *(*ssl_new)(void *);
    void (*ssl_free)(void *);
    int (*ssl_set_fd)(void *, int);
    int (*ssl_connect)(void *);
    int (*ssl_write)(void *, const void *, int);
    int (*ssl_read)(void *, void *, int);
    int (*ssl_pending)(const void *);
    int (*ssl_get_error)(const void *, int);
    long (*ssl_get_verify_result)(const void *);
    void *(*ssl_get0_param)(void *);
    int (*ssl_set1_host)(void *, const char *);
    int (*x509_verify_param_set1_ip_asc)(void *, const char *);
    int (*ssl_shutdown)(void *);
    int (*ssl_ctrl)(void *, int, long, void *);
    unsigned long (*err_get_error)(void);
    char *(*err_error_string_n)(unsigned long, char *, size_t);
} ae_tls_api;

static ae_tls_api ae_tls AE_TLS_UNUSED;
static int ae_tls_state AE_TLS_UNUSED = 0;

static int ae_tls_load(void) {
    if (ae_tls_state != 0) return ae_tls_state == 1;
    ae_tls_state = 2;
    ae_tls.ssl_lib = dlopen("libssl.so.3", RTLD_NOW);
    if (!ae_tls.ssl_lib) ae_tls.ssl_lib = dlopen("libssl.so", RTLD_NOW);
    if (!ae_tls.ssl_lib) return 0;
    ae_tls.crypto_lib = dlopen("libcrypto.so.3", RTLD_NOW);
    if (!ae_tls.crypto_lib) ae_tls.crypto_lib = dlopen("libcrypto.so", RTLD_NOW);
    if (!ae_tls.crypto_lib) return 0;
#define AE_TLS_RESOLVE(field, library, symbol) do { \
        void *resolved = dlsym(ae_tls.library, symbol); \
        if (!resolved) return 0; \
        memcpy(&ae_tls.field, &resolved, sizeof resolved); \
    } while (0)
    AE_TLS_RESOLVE(tls_client_method, ssl_lib, "TLS_client_method");
    AE_TLS_RESOLVE(ssl_ctx_new, ssl_lib, "SSL_CTX_new");
    AE_TLS_RESOLVE(ssl_ctx_free, ssl_lib, "SSL_CTX_free");
    AE_TLS_RESOLVE(ssl_ctx_set_default_verify_paths, ssl_lib, "SSL_CTX_set_default_verify_paths");
    AE_TLS_RESOLVE(ssl_ctx_set_verify, ssl_lib, "SSL_CTX_set_verify");
    AE_TLS_RESOLVE(ssl_new, ssl_lib, "SSL_new");
    AE_TLS_RESOLVE(ssl_free, ssl_lib, "SSL_free");
    AE_TLS_RESOLVE(ssl_set_fd, ssl_lib, "SSL_set_fd");
    AE_TLS_RESOLVE(ssl_connect, ssl_lib, "SSL_connect");
    AE_TLS_RESOLVE(ssl_write, ssl_lib, "SSL_write");
    AE_TLS_RESOLVE(ssl_read, ssl_lib, "SSL_read");
    AE_TLS_RESOLVE(ssl_pending, ssl_lib, "SSL_pending");
    AE_TLS_RESOLVE(ssl_get_error, ssl_lib, "SSL_get_error");
    AE_TLS_RESOLVE(ssl_get_verify_result, ssl_lib, "SSL_get_verify_result");
    AE_TLS_RESOLVE(ssl_get0_param, ssl_lib, "SSL_get0_param");
    AE_TLS_RESOLVE(ssl_set1_host, ssl_lib, "SSL_set1_host");
    AE_TLS_RESOLVE(x509_verify_param_set1_ip_asc, crypto_lib, "X509_VERIFY_PARAM_set1_ip_asc");
    AE_TLS_RESOLVE(ssl_shutdown, ssl_lib, "SSL_shutdown");
    AE_TLS_RESOLVE(ssl_ctrl, ssl_lib, "SSL_ctrl");
    AE_TLS_RESOLVE(err_get_error, crypto_lib, "ERR_get_error");
    AE_TLS_RESOLVE(err_error_string_n, crypto_lib, "ERR_error_string_n");
#undef AE_TLS_RESOLVE
    ae_tls_state = 1;
    return 1;
}

static void ae_tls_last_error(char *out, size_t size) {
    const unsigned long code = ae_tls.err_get_error();
    if (code == 0) { snprintf(out, size, "no OpenSSL error recorded"); return; }
    ae_tls.err_error_string_n(code, out, size);
}
#endif

static int ae_tls_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_TLS_MAX_SLOTS) return -1;
    if (!ae_tls_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}

#ifdef _WIN32
// SChannel client. The runtime declares Windows entry points instead of
// including windows.h, so the SSPI types and constants this file needs are
// spelled out here; secur32.dll is loaded by name like ws2_32.dll.
typedef struct ae_sec_handle {
    uintptr_t lower;
    uintptr_t upper;
} ae_sec_handle;

typedef struct ae_sec_buffer {
    unsigned long cb_buffer;
    unsigned long buffer_type;
    void *pv_buffer;
} ae_sec_buffer;

typedef struct ae_sec_buffer_desc {
    unsigned long version;
    unsigned long count;
    ae_sec_buffer *buffers;
} ae_sec_buffer_desc;

typedef struct ae_sec_stream_sizes {
    unsigned long header;
    unsigned long trailer;
    unsigned long maximum_message;
    unsigned long buffers;
    unsigned long block_size;
} ae_sec_stream_sizes;

#define AE_SEC_E_OK 0L
#define AE_SEC_I_CONTINUE_NEEDED 0x00090312L
#define AE_SEC_I_INCOMPLETE_CREDENTIALS 0x0009031DL
#define AE_SEC_I_CONTEXT_EXPIRED 0x00090317L
#define AE_SEC_I_RENEGOTIATE 0x00090321L
#define AE_SEC_E_INCOMPLETE_MESSAGE ((long)0x80090318)
#define AE_SECPKG_CRED_OUTBOUND 2UL
#define AE_SECBUFFER_VERSION 0UL
#define AE_SECBUFFER_EMPTY 0UL
#define AE_SECBUFFER_DATA 1UL
#define AE_SECBUFFER_TOKEN 2UL
#define AE_SECBUFFER_EXTRA 5UL
#define AE_SECBUFFER_STREAM_TRAILER 6UL
#define AE_SECBUFFER_STREAM_HEADER 7UL
#define AE_SECPKG_ATTR_STREAM_SIZES 4UL
#define AE_ISC_FLAGS (0x00000004UL | 0x00000008UL | 0x00000010UL | 0x00000100UL | 0x00004000UL | 0x00008000UL)

typedef long (__stdcall *ae_acquire_credentials_fn)(wchar_t *, wchar_t *, unsigned long, void *, void *, void *, void *, ae_sec_handle *, void *);
typedef long (__stdcall *ae_initialize_context_fn)(ae_sec_handle *, ae_sec_handle *, wchar_t *, unsigned long, unsigned long, unsigned long, ae_sec_buffer_desc *, unsigned long, ae_sec_handle *, ae_sec_buffer_desc *, unsigned long *, void *);
typedef long (__stdcall *ae_query_context_attributes_fn)(ae_sec_handle *, unsigned long, void *);
typedef long (__stdcall *ae_encrypt_message_fn)(ae_sec_handle *, unsigned long, ae_sec_buffer_desc *, unsigned long);
typedef long (__stdcall *ae_decrypt_message_fn)(ae_sec_handle *, ae_sec_buffer_desc *, unsigned long, unsigned long *);
typedef long (__stdcall *ae_free_context_buffer_fn)(void *);
typedef long (__stdcall *ae_delete_security_context_fn)(ae_sec_handle *);
typedef long (__stdcall *ae_free_credentials_handle_fn)(ae_sec_handle *);

typedef struct ae_cert_enhkey_usage {
    unsigned long c_usage;
    char **usage;
} ae_cert_enhkey_usage;

typedef struct ae_cert_usage_match {
    unsigned long dw_type;
    ae_cert_enhkey_usage usage;
} ae_cert_usage_match;

typedef struct ae_cert_chain_para {
    unsigned long cb_size;
    ae_cert_usage_match requested_usage;
} ae_cert_chain_para;

typedef struct ae_cert_policy_ssl {
    unsigned long cb_size;
    unsigned long flags;
    unsigned long subject_index;
    unsigned long application_type;
    wchar_t *server_name;
} ae_cert_policy_ssl;

typedef struct ae_cert_policy_para {
    unsigned long cb_size;
    unsigned long flags;
    void *extra;
} ae_cert_policy_para;

typedef struct ae_cert_policy_status {
    unsigned long cb_size;
    unsigned long error;
    long chain_index;
    long element_index;
    void *extra;
} ae_cert_policy_status;

typedef long (__stdcall *ae_cert_get_chain_fn)(void *, void *, void *, void *, ae_cert_chain_para *, unsigned long, void *, void **);
typedef long (__stdcall *ae_cert_verify_policy_fn)(const char *, void *, ae_cert_policy_para *, ae_cert_policy_status *);
typedef void (__stdcall *ae_cert_free_chain_fn)(void *);

typedef struct ae_schannel_api {
    void *library;
    void *crypt32;
    ae_cert_get_chain_fn get_chain;
    ae_cert_verify_policy_fn verify_policy;
    ae_cert_free_chain_fn free_chain;
    ae_acquire_credentials_fn acquire;
    ae_initialize_context_fn initialize;
    ae_query_context_attributes_fn query;
    ae_encrypt_message_fn encrypt;
    ae_decrypt_message_fn decrypt;
    ae_free_context_buffer_fn free_buffer;
    ae_delete_security_context_fn delete_context;
    ae_free_credentials_handle_fn free_credentials;
} ae_schannel_api;

typedef struct ae_schannel_cred {
    unsigned long dwVersion;
    unsigned long cCreds;
    void *paCred;
    void *hRootStore;
    unsigned long cMappers;
    void *aphMappers;
    unsigned long cSupportedAlgs;
    unsigned long *palgSupportedAlgs;
    unsigned long grbitEnabledProtocols;
    unsigned long dwMinimumCipherStrength;
    unsigned long dwMaximumCipherStrength;
    unsigned long dwSessionLifespan;
    unsigned long dwFlags;
    unsigned long dwCredFormat;
} ae_schannel_cred;

#define AE_SCHANNEL_CRED_VERSION 4UL
#define AE_SCH_USE_STRONG_CRYPTO 0x00400000UL
#define AE_SP_PROT_TLS1_2_CLIENT 0x00000800UL
#define AE_SP_PROT_TLS1_3_CLIENT 0x00002000UL

static ae_schannel_api ae_schannel AE_TLS_UNUSED;
static int ae_schannel_state AE_TLS_UNUSED = 0;

static int ae_schannel_load(void) {
    if (ae_schannel_state != 0) return ae_schannel_state == 1;
    ae_schannel_state = 2;
    ae_schannel.library = LoadLibraryW(L"secur32.dll");
    if (!ae_schannel.library) return 0;
#define AE_SCHANNEL_RESOLVE(field, symbol) do { \
        void *resolved = GetProcAddress(ae_schannel.library, symbol); \
        if (!resolved) return 0; \
        memcpy(&ae_schannel.field, &resolved, sizeof resolved); \
    } while (0)
    AE_SCHANNEL_RESOLVE(acquire, "AcquireCredentialsHandleW");
    AE_SCHANNEL_RESOLVE(initialize, "InitializeSecurityContextW");
    AE_SCHANNEL_RESOLVE(query, "QueryContextAttributesW");
    AE_SCHANNEL_RESOLVE(encrypt, "EncryptMessage");
    AE_SCHANNEL_RESOLVE(decrypt, "DecryptMessage");
    AE_SCHANNEL_RESOLVE(free_buffer, "FreeContextBuffer");
    AE_SCHANNEL_RESOLVE(delete_context, "DeleteSecurityContext");
    AE_SCHANNEL_RESOLVE(free_credentials, "FreeCredentialsHandle");
#undef AE_SCHANNEL_RESOLVE
    ae_schannel.crypt32 = LoadLibraryW(L"crypt32.dll");
    if (!ae_schannel.crypt32) return 0;
#define AE_CRYPT32_RESOLVE(field, symbol) do {         void *resolved = GetProcAddress(ae_schannel.crypt32, symbol);         if (!resolved) return 0;         memcpy(&ae_schannel.field, &resolved, sizeof resolved);     } while (0)
    AE_CRYPT32_RESOLVE(get_chain, "CertGetCertificateChain");
    AE_CRYPT32_RESOLVE(verify_policy, "CertVerifyCertificateChainPolicy");
    AE_CRYPT32_RESOLVE(free_chain, "CertFreeCertificateChain");
#undef AE_CRYPT32_RESOLVE
    ae_schannel_state = 1;
    return 1;
}

// Send every byte of `data` on the socket.
static int ae_tls_win_send_all(int fd, const char *data, unsigned long length) {
    unsigned long sent = 0;
    while (sent < length) {
        const int64_t written = ae_net_tcp_os_send((ae_net_tcp_socket)fd, data + sent, (int64_t)(length - sent));
        if (written <= 0) return 0;
        sent += (unsigned long)written;
    }
    return 1;
}

// Grow the session input buffer and read one chunk into it. Returns the bytes
// read, or 0 at end of stream.
static unsigned long ae_tls_win_fill(ae_tls_slot *slot, int fd) {
    if (slot->in_len == slot->in_cap) {
        const unsigned long grown = slot->in_cap == 0 ? 16384UL : slot->in_cap * 2UL;
        unsigned char *next = (unsigned char *)realloc(slot->in, grown);
        if (!next) ae_trap("out of memory");
        slot->in = next;
        slot->in_cap = grown;
    }
    const int64_t got = ae_net_tcp_os_recv((ae_net_tcp_socket)fd, (char *)slot->in + slot->in_len, (int64_t)(slot->in_cap - slot->in_len));
    if (got <= 0) return 0;
    slot->in_len += (unsigned long)got;
    return (unsigned long)got;
}

#define AE_SECPKG_ATTR_REMOTE_CERT_CONTEXT 0x53UL

static void ae_tls_win_verify_peer(ae_tls_slot *slot, const wchar_t *host, size_t line, size_t column) {
    void *cert = NULL;
    if (ae_schannel.query((ae_sec_handle *)&slot->ctxt, AE_SECPKG_ATTR_REMOTE_CERT_CONTEXT, &cert) != AE_SEC_E_OK || !cert) {
        ae_fail_at("tls_connect: cannot read the server certificate", line, column);
    }
    ae_cert_chain_para chain_para;
    memset(&chain_para, 0, sizeof chain_para);
    chain_para.cb_size = sizeof chain_para;
    void *chain = NULL;
    if (!ae_schannel.get_chain(NULL, cert, NULL, NULL, &chain_para, 0, NULL, &chain) || !chain) {
        ae_fail_at("tls_connect: cannot build the server certificate chain", line, column);
    }
    ae_cert_policy_ssl ssl;
    memset(&ssl, 0, sizeof ssl);
    ssl.cb_size = sizeof ssl;
    ssl.server_name = (wchar_t *)host;
    ae_cert_policy_para policy;
    memset(&policy, 0, sizeof policy);
    policy.cb_size = sizeof policy;
    policy.extra = &ssl;
    ae_cert_policy_status status;
    memset(&status, 0, sizeof status);
    status.cb_size = sizeof status;
    const long ok = ae_schannel.verify_policy((const char *)(intptr_t)4, chain, &policy, &status);
    ae_schannel.free_chain(chain);
    if (!ok || status.error != 0) {
        char message[128];
        snprintf(message, sizeof message, "tls_connect: certificate verification failed (0x%08lx)", (unsigned long)status.error);
        ae_fail_at(message, line, column);
    }
}

static int64_t ae_tls_win_connect(ae_str host, int64_t port, size_t line, size_t column) {
    if (!ae_schannel_load()) ae_fail_at("tls_connect: secur32.dll is not available", line, column);
    const int64_t fd = ae_net_tcp_connect(host, port, line, column);
    int slot_index = -1;
    for (int i = 0; i < AE_TLS_MAX_SLOTS; i++) {
        if (!ae_tls_slots[i].used) { slot_index = i; break; }
    }
    if (slot_index < 0) {
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: too many open TLS connections", line, column);
    }
    ae_tls_slot *slot = &ae_tls_slots[slot_index];
    memset(slot, 0, sizeof *slot);
    slot->fd = (int)fd;
    wchar_t target[512];
    const int target_len = MultiByteToWideChar(65001 /* CP_UTF8 */, 0, host.ptr, -1, target, 512);
    if (target_len <= 0) {
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: the host name is not valid UTF-8", line, column);
    }
    wchar_t package[] = L"Microsoft Unified Security Protocol Provider";
    // The default credentials of the UNISP package pick the protocol set the
    // machine was provisioned with, which on current Windows excludes TLS 1.3.
    // An explicit SCHANNEL_CRED enables 1.2 and 1.3 with strong crypto, the
    // same set curl's Schannel backend requests.
    ae_schannel_cred cred_data;
    memset(&cred_data, 0, sizeof cred_data);
    cred_data.dwVersion = AE_SCHANNEL_CRED_VERSION;
    cred_data.dwFlags = AE_SCH_USE_STRONG_CRYPTO;
    cred_data.grbitEnabledProtocols = AE_SP_PROT_TLS1_2_CLIENT | AE_SP_PROT_TLS1_3_CLIENT;
    long status = ae_schannel.acquire(NULL, package, AE_SECPKG_CRED_OUTBOUND, NULL, &cred_data, NULL, NULL, (ae_sec_handle *)&slot->cred, NULL);
    if (status != AE_SEC_E_OK) {
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        char message[96];
        snprintf(message, sizeof message, "tls_connect: cannot acquire an SChannel credential (0x%08lx)", (unsigned long)status);
        ae_fail_at(message, line, column);
    }
    slot->have_cred = 1;
    // Handshake input is fed one complete TLS record at a time. SChannel does
    // not retain a record it could not finish parsing, and a read that cut a
    // flight in half is the normal case, so record framing has to live here.
    for (int round = 0; round < 64; round++) {
        unsigned long fed = 0;
        if (slot->have_ctxt && slot->in_len > 0) {
            for (;;) {
                if (slot->in_len >= 5) {
                    fed = 5UL + (((unsigned long)slot->in[3] << 8) | (unsigned long)slot->in[4]);
                    if (slot->in_len >= fed) break;
                }
                if (ae_tls_win_fill(slot, slot->fd) == 0) {
                    ae_fail_at("tls_connect: the server closed during the handshake", line, column);
                }
            }
        }
        ae_sec_buffer output = {0, AE_SECBUFFER_TOKEN, NULL};
        ae_sec_buffer_desc output_desc = {AE_SECBUFFER_VERSION, 1, &output};
        ae_sec_buffer input = {fed, AE_SECBUFFER_TOKEN, fed ? slot->in : NULL};
        ae_sec_buffer_desc input_desc = {AE_SECBUFFER_VERSION, 1, &input};
        unsigned long attributes = 0;
        status = ae_schannel.initialize((ae_sec_handle *)&slot->cred,
                                        slot->have_ctxt ? (ae_sec_handle *)&slot->ctxt : NULL,
                                        target, AE_ISC_FLAGS, 0, 0,
                                        fed ? &input_desc : NULL, 0,
                                        slot->have_ctxt ? NULL : (ae_sec_handle *)&slot->ctxt,
                                        &output_desc, &attributes, NULL);
        slot->have_ctxt = 1;
        if (output.cb_buffer) {
            if (!ae_tls_win_send_all(slot->fd, (const char *)output.pv_buffer, output.cb_buffer)) {
                ae_fail_at("tls_connect: cannot send the handshake token", line, column);
            }
            (void)ae_schannel.free_buffer(output.pv_buffer);
        }
        // The record just handed to SChannel is consumed whether or not it
        // produced a token: a provider that returns EXTRA points into the
        // same buffer, and the tail then moves to the front.
        unsigned long extra = 0;
        if (input.buffer_type == AE_SECBUFFER_EXTRA) extra = input.cb_buffer;
        const unsigned long consumed = fed > extra ? fed - extra : 0;
        if (status == AE_SEC_E_INCOMPLETE_MESSAGE) {
            if (ae_tls_win_fill(slot, slot->fd) == 0) {
                ae_fail_at("tls_connect: the server closed during the handshake", line, column);
            }
            continue;
        }
        if (status != AE_SEC_I_CONTINUE_NEEDED && status != AE_SEC_I_INCOMPLETE_CREDENTIALS && status != AE_SEC_E_OK) {
            char message[96];
            snprintf(message, sizeof message, "tls_connect: handshake failed (0x%08lx)", (unsigned long)status);
            ae_fail_at(message, line, column);
        }
        const unsigned long remaining = slot->in_len > consumed ? slot->in_len - consumed : 0;
        if (remaining) memmove(slot->in, slot->in + consumed, remaining);
        slot->in_len = remaining;
        if (status == AE_SEC_E_OK) break;
        if (fed == 0 || output.cb_buffer > 0) {
            if (ae_tls_win_fill(slot, slot->fd) == 0) {
                ae_fail_at("tls_connect: the server closed during the handshake", line, column);
            }
        }
    }
    if (status != AE_SEC_E_OK) ae_fail_at("tls_connect: the handshake did not complete", line, column);
    ae_tls_win_verify_peer(slot, target, line, column);
    ae_sec_stream_sizes sizes;
    memset(&sizes, 0, sizeof sizes);
    if (ae_schannel.query((ae_sec_handle *)&slot->ctxt, AE_SECPKG_ATTR_STREAM_SIZES, &sizes) != AE_SEC_E_OK) {
        ae_fail_at("tls_connect: cannot query the stream sizes", line, column);
    }
    slot->header_size = sizes.header;
    slot->trailer_size = sizes.trailer;
    slot->max_message = sizes.maximum_message;
    slot->used = 1;
    return (int64_t)(slot_index + 1);
}

static int64_t ae_tls_win_send(int64_t handle, ae_str data, size_t line, size_t column) {
    const int index = ae_tls_slot_of(handle);
    if (index < 0) ae_fail_at("tls_send on a closed handle", line, column);
    ae_tls_slot *slot = &ae_tls_slots[index];
    if (data.len <= 0) return 0;
    if (slot->max_message == 0) ae_fail_at("tls_send: the TLS record limit is zero", line, column);
    unsigned long offset = 0;
    const unsigned long length = (unsigned long)data.len;
    while (offset < length) {
        const unsigned long chunk = length - offset < slot->max_message
            ? length - offset : slot->max_message;
        const unsigned long total = slot->header_size + chunk + slot->trailer_size;
        unsigned char *buffer = (unsigned char *)malloc(total);
        if (!buffer) ae_trap("out of memory");
        memcpy(buffer + slot->header_size, data.ptr + offset, chunk);
        ae_sec_buffer buffers[4];
        buffers[0].cb_buffer = slot->header_size;
        buffers[0].buffer_type = AE_SECBUFFER_STREAM_HEADER;
        buffers[0].pv_buffer = buffer;
        buffers[1].cb_buffer = chunk;
        buffers[1].buffer_type = AE_SECBUFFER_DATA;
        buffers[1].pv_buffer = buffer + slot->header_size;
        buffers[2].cb_buffer = slot->trailer_size;
        buffers[2].buffer_type = AE_SECBUFFER_STREAM_TRAILER;
        buffers[2].pv_buffer = buffer + slot->header_size + chunk;
        buffers[3].cb_buffer = 0;
        buffers[3].buffer_type = AE_SECBUFFER_EMPTY;
        buffers[3].pv_buffer = NULL;
        ae_sec_buffer_desc desc = {AE_SECBUFFER_VERSION, 4, buffers};
        const long status = ae_schannel.encrypt((ae_sec_handle *)&slot->ctxt, 0, &desc, 0);
        if (status != AE_SEC_E_OK) {
            free(buffer);
            char message[96];
            snprintf(message, sizeof message, "tls_send: encryption failed (0x%08lx)", (unsigned long)status);
            ae_fail_at(message, line, column);
        }
        const int ok = ae_tls_win_send_all(slot->fd, (const char *)buffer, total);
        free(buffer);
        if (!ok) ae_fail_at("tls_send: the connection closed", line, column);
        offset += chunk;
    }
    return data.len;
}

static ae_str ae_tls_win_recv(int64_t handle, int64_t limit, size_t line, size_t column) {
    const int index = ae_tls_slot_of(handle);
    if (index < 0) ae_fail_at("tls_recv on a closed handle", line, column);
    ae_tls_slot *slot = &ae_tls_slots[index];
    if (limit < 0) limit = 0;
    // Bytes held over from a record that was larger than the caller's limit.
    if (slot->pending_len > slot->pending_pos) {
        const unsigned long available = slot->pending_len - slot->pending_pos;
        const unsigned long take = available < (unsigned long)limit ? available : (unsigned long)limit;
        char *held = (char *)ae_alloc_try((size_t)take + 1u);
        if (!held) ae_trap("out of memory");
        memcpy(held, slot->pending + slot->pending_pos, take);
        held[take] = 0;
        slot->pending_pos += take;
        if (slot->pending_pos == slot->pending_len) {
            slot->pending_len = 0;
            slot->pending_pos = 0;
        }
        return ae_str_from_parts(held, (int64_t)take, true);
    }
    for (;;) {
        // A whole TLS record: five-byte header, then the declared length.
        unsigned long record = 0;
        for (;;) {
            if (slot->in_len >= 5) {
                record = 5UL + (((unsigned long)slot->in[3] << 8) | (unsigned long)slot->in[4]);
                if (slot->in_len >= record) break;
            }
            if (ae_tls_win_fill(slot, slot->fd) == 0) return ae_str_from_parts("", 0, false);
        }
        ae_sec_buffer buffers[4];
        buffers[0].cb_buffer = record;
        buffers[0].buffer_type = AE_SECBUFFER_DATA;
        buffers[0].pv_buffer = slot->in;
        for (int i = 1; i < 4; i++) {
            buffers[i].cb_buffer = 0;
            buffers[i].buffer_type = AE_SECBUFFER_EMPTY;
            buffers[i].pv_buffer = NULL;
        }
        ae_sec_buffer_desc desc = {AE_SECBUFFER_VERSION, 4, buffers};
        unsigned long quality = 0;
        const long status = ae_schannel.decrypt((ae_sec_handle *)&slot->ctxt, &desc, 0, &quality);
        if (status == AE_SEC_E_INCOMPLETE_MESSAGE) {
            if (ae_tls_win_fill(slot, slot->fd) == 0) return ae_str_from_parts("", 0, false);
            continue;
        }
        if (status == AE_SEC_I_CONTEXT_EXPIRED) {
            slot->in_len = 0;
            return ae_str_from_parts("", 0, false);
        }
        if (status != AE_SEC_E_OK) {
            char message[96];
            snprintf(message, sizeof message, "tls_recv: decryption failed (0x%08lx)", (unsigned long)status);
            ae_fail_at(message, line, column);
        }
        // SChannel reports the decrypted record as a stream header buffer
        // followed by the data buffer, so the plaintext is whichever buffer
        // carries SECBUFFER_DATA, not buffers[0]. Any following record is
        // reported as SECBUFFER_EXTRA and stays in the transport buffer.
        ae_sec_buffer *plain_buffer = NULL;
        unsigned long extra = 0;
        for (int i = 0; i < 4; i++) {
            if (buffers[i].buffer_type == AE_SECBUFFER_DATA) plain_buffer = &buffers[i];
            if (buffers[i].buffer_type == AE_SECBUFFER_EXTRA) extra = buffers[i].cb_buffer;
        }
        (void)extra;
        const unsigned long plain = plain_buffer ? plain_buffer->cb_buffer : 0;
        const char *plain_text = plain_buffer ? (const char *)plain_buffer->pv_buffer : "";
        if (plain == 0) {
            // A record that carries no application data (a TLS 1.3 session
            // ticket, a key update or an alert) leaves nothing to return.
            const unsigned long remaining = slot->in_len > record ? slot->in_len - record : 0;
            if (remaining) memmove(slot->in, slot->in + record, remaining);
            slot->in_len = remaining;
            continue;
        }
        if (plain > (unsigned long)limit) {
            // Hand back what fits; keep the remainder for the next call. The
            // plaintext lives inside the transport buffer, so every copy out
            // must happen before the consumed record is moved to the front.
            unsigned long keep = plain - (unsigned long)limit;
            if (slot->pending_cap < keep) {
                unsigned char *grown = (unsigned char *)realloc(slot->pending, keep);
                if (!grown) ae_trap("out of memory");
                slot->pending = grown;
                slot->pending_cap = keep;
            }
            memcpy(slot->pending, plain_text + limit, keep);
            slot->pending_len = keep;
            slot->pending_pos = 0;
            const unsigned long take = (unsigned long)limit;
            char *out = (char *)ae_alloc_try((size_t)take + 1u);
            if (!out) ae_trap("out of memory");
            memcpy(out, plain_text, take);
            out[take] = 0;
            const unsigned long remaining = slot->in_len > record ? slot->in_len - record : 0;
            if (remaining) memmove(slot->in, slot->in + record, remaining);
            slot->in_len = remaining;
            return ae_str_from_parts(out, (int64_t)take, true);
        }
        char *out = (char *)ae_alloc_try((size_t)plain + 1u);
        if (!out) ae_trap("out of memory");
        memcpy(out, plain_text, plain);
        out[plain] = 0;
        const unsigned long remaining = slot->in_len > record ? slot->in_len - record : 0;
        if (remaining) memmove(slot->in, slot->in + record, remaining);
        slot->in_len = remaining;
        return ae_str_from_parts(out, (int64_t)plain, true);
    }
}

static int64_t ae_tls_win_close(int64_t handle) {
    const int index = ae_tls_slot_of(handle);
    if (index < 0) return 0;
    ae_tls_slot *slot = &ae_tls_slots[index];
    if (slot->have_ctxt) (void)ae_schannel.delete_context((ae_sec_handle *)&slot->ctxt);
    if (slot->have_cred) (void)ae_schannel.free_credentials((ae_sec_handle *)&slot->cred);
    (void)ae_net_tcp_os_close((ae_net_tcp_socket)slot->fd);
    free(slot->in);
    free(slot->pending);
    memset(slot, 0, sizeof *slot);
    return 0;
}
#endif

static inline int64_t ae_tls_connect(ae_str host, int64_t port, size_t line, size_t column) {
#ifndef _WIN32
    if (!ae_tls_load()) ae_fail_at("tls_connect: libssl.so.3 is not available", line, column);
    const int64_t fd = ae_net_tcp_connect(host, port, line, column);
    void *ctx = ae_tls.ssl_ctx_new(ae_tls.tls_client_method());
    if (!ctx) {
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: cannot create a TLS context", line, column);
    }
    (void)ae_tls.ssl_ctx_set_default_verify_paths(ctx);
    ae_tls.ssl_ctx_set_verify(ctx, 1, NULL);
    void *ssl = ae_tls.ssl_new(ctx);
    if (!ssl) {
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: cannot create a TLS session", line, column);
    }
    if (ae_tls.ssl_set_fd(ssl, (int)fd) != 1) {
        ae_tls.ssl_free(ssl);
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: cannot bind the socket", line, column);
    }
    char *host_name = (char *)malloc((size_t)host.len + 1u);
    if (!host_name) {
        ae_tls.ssl_free(ssl);
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: out of memory", line, column);
    }
    memcpy(host_name, host.ptr, (size_t)host.len);
    host_name[host.len] = 0;
    int is_ip = 0;
    for (int64_t i = 0; i < host.len; i++) {
        const char ch = host_name[i];
        if (ch == ':') { is_ip = 1; break; }
        if (ch != '.' && (ch < '0' || ch > '9')) { is_ip = 0; break; }
        if (i + 1 == host.len && ch >= '0' && ch <= '9') is_ip = 1;
    }
    int host_ok = 0;
    if (is_ip) {
        void *param = ae_tls.ssl_get0_param(ssl);
        host_ok = param && ae_tls.x509_verify_param_set1_ip_asc(param, host_name) == 1;
    } else {
        host_ok = ae_tls.ssl_set1_host(ssl, host_name) == 1;
    }
    // SNI expects the name independently of the certificate constraint above.
    if (!is_ip) (void)ae_tls.ssl_ctrl(ssl, 55, 0, (void *)host_name);
    if (!host_ok) {
        free(host_name);
        ae_tls.ssl_free(ssl);
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: cannot configure certificate host verification", line, column);
    }
    if (ae_tls.ssl_connect(ssl) != 1) {
        char message[320];
        char detail[240];
        ae_tls_last_error(detail, sizeof detail);
        snprintf(message, sizeof message, "tls_connect: handshake failed: %s", detail);
        free(host_name);
        ae_tls.ssl_free(ssl);
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at(message, line, column);
    }
    const long verify_result = ae_tls.ssl_get_verify_result(ssl);
    if (verify_result != 0) {
        char message[160];
        snprintf(message, sizeof message, "tls_connect: certificate verification failed (%ld)", verify_result);
        free(host_name);
        ae_tls.ssl_free(ssl);
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at(message, line, column);
    }
    free(host_name);
    int slot = -1;
    for (int i = 0; i < AE_TLS_MAX_SLOTS; i++) {
        if (!ae_tls_slots[i].used) { slot = i; break; }
    }
    if (slot < 0) {
        ae_tls.ssl_free(ssl);
        ae_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail_at("tls_connect: too many open TLS connections", line, column);
    }
    ae_tls_slots[slot].ssl = ssl;
    ae_tls_slots[slot].ctx = ctx;
    ae_tls_slots[slot].fd = (int)fd;
    ae_tls_slots[slot].used = 1;
    return (int64_t)(slot + 1);
#else
    return ae_tls_win_connect(host, port, line, column);
#endif
}

static inline int64_t ae_tls_send(int64_t handle, ae_str data, size_t line, size_t column) {
#ifdef _WIN32
    return ae_tls_win_send(handle, data, line, column);
#else
    const int slot = ae_tls_slot_of(handle);
    if (slot < 0) ae_fail_at("tls_send on a closed handle", line, column);
    void *ssl = ae_tls_slots[slot].ssl;
    int64_t total = 0;
    while (total < data.len) {
        const int written = ae_tls.ssl_write(ssl, data.ptr + total, (int)(data.len - total));
        if (written > 0) { total += written; continue; }
        const int err = ae_tls.ssl_get_error(ssl, written);
        if (err == 2 || err == 3) continue;
        char message[320];
        char detail[240];
        ae_tls_last_error(detail, sizeof detail);
        snprintf(message, sizeof message, "tls_send failed: %s", detail);
        ae_fail_at(message, line, column);
    }
    return total;
#endif
}

static inline ae_str ae_tls_recv(int64_t handle, int64_t limit, size_t line, size_t column) {
#ifdef _WIN32
    return ae_tls_win_recv(handle, limit, line, column);
#else
    const int slot = ae_tls_slot_of(handle);
    if (slot < 0) ae_fail_at("tls_recv on a closed handle", line, column);
    if (limit < 0) limit = 0;
    char *buffer = (char *)ae_alloc_try((size_t)limit + 1u);
    if (!buffer) ae_trap("out of memory");
    void *ssl = ae_tls_slots[slot].ssl;
    for (;;) {
        const int got = ae_tls.ssl_read(ssl, buffer, (int)limit);
        if (got > 0) {
            buffer[got] = 0;
            return ae_str_from_parts(buffer, got, true);
        }
        const int err = ae_tls.ssl_get_error(ssl, got);
        if (err == 6) {
            free(buffer);
            return ae_str_from_parts("", 0, false);
        }
        if (err == 2 || err == 3) continue;
        char message[320];
        char detail[240];
        ae_tls_last_error(detail, sizeof detail);
        snprintf(message, sizeof message, "tls_recv failed: %s", detail);
        free(buffer);
        ae_fail_at(message, line, column);
    }
#endif
}

static int64_t ae_tls_wait_read_ffi(int64_t handle, int64_t timeout_ms) {
#ifndef _WIN32
    const int index = ae_tls_slot_of(handle);
    if (index < 0 || timeout_ms < 0 || timeout_ms > 3600000) return -1;
    ae_tls_slot *slot = &ae_tls_slots[index];
    if (slot->fd < 0) return -1;
    if (ae_tls_state == 1 && ae_tls.ssl_pending && ae_tls.ssl_pending(slot->ssl) > 0) return 1;
    const int ready = ae_net_tcp_os_wait_read(
        (ae_net_tcp_socket)(intptr_t)slot->fd, timeout_ms, 0, 0);
    return ready < 0 ? -1 : (ready > 0 ? 1 : 0);
#else
    const int index = ae_tls_slot_of(handle);
    if (index < 0 || timeout_ms < 0 || timeout_ms > 3600000) return -1;
    ae_tls_slot *slot = &ae_tls_slots[index];
    if (slot->pending_len > slot->pending_pos) return 1;
    if (slot->fd < 0) return -1;
    const int ready = ae_net_tcp_os_wait_read(
        (ae_net_tcp_socket)(intptr_t)slot->fd, timeout_ms, 0, 0);
    return ready < 0 ? -1 : (ready > 0 ? 1 : 0);
#endif
}

static inline int64_t ae_tls_close(int64_t handle, size_t line, size_t column) {
#ifdef _WIN32
    (void)line;
    (void)column;
    return ae_tls_win_close(handle);
#else
    (void)line;
    (void)column;
    const int slot = ae_tls_slot_of(handle);
    if (slot < 0) return 0;
    (void)ae_tls.ssl_shutdown(ae_tls_slots[slot].ssl);
    ae_tls.ssl_free(ae_tls_slots[slot].ssl);
    ae_tls.ssl_ctx_free(ae_tls_slots[slot].ctx);
    (void)ae_net_tcp_os_close((ae_net_tcp_socket)ae_tls_slots[slot].fd);
    ae_tls_slots[slot].ssl = NULL;
    ae_tls_slots[slot].ctx = NULL;
    ae_tls_slots[slot].fd = -1;
    ae_tls_slots[slot].used = 0;
    return 0;
#endif
}

// Native plugin host. A plugin exports `const char *entry(const char *input)`.
// The host copies both directions, so plugin-owned static memory never enters
// the AE allocator and a plugin may reuse one result buffer per call.
//
// POSIX isolates every loaded library behind a small worker process. A plugin
// that crashes or hangs therefore terminates only its worker; the host reports
// the failure at the call site before it exits. Windows keeps the in-process
// loader until its process creation and handle-transfer path has native
// verification.
#ifndef _WIN32
#include <sys/wait.h>
#include <signal.h>
#include <poll.h>
#else
extern __declspec(dllimport) void * __stdcall LoadLibraryW(const wchar_t *name);
extern __declspec(dllimport) void * __stdcall GetProcAddress(void *module, const char *name);
extern __declspec(dllimport) int __stdcall FreeLibrary(void *module);
#endif
#define AE_PLUGIN_MAX_SLOTS 32
#define AE_PLUGIN_RESULT_LIMIT (16u * 1024u * 1024u)
#define AE_PLUGIN_DEFAULT_TIMEOUT_MS 30000
#if defined(__GNUC__) || defined(__clang__)
#define AE_PLUGIN_UNUSED __attribute__((unused))
#else
#define AE_PLUGIN_UNUSED
#endif
typedef struct {
    void *library;
    int used;
#ifndef _WIN32
    int cmd_fd;
    int resp_fd;
    int64_t pid;
    char *manifest;
    size_t manifest_len;
#endif
} ae_plugin_slot;
static ae_plugin_slot ae_plugin_slots[AE_PLUGIN_MAX_SLOTS] AE_PLUGIN_UNUSED;
static atomic_flag ae_plugin_table_lock AE_PLUGIN_UNUSED = ATOMIC_FLAG_INIT;

static inline void ae_plugin_table_acquire(void) {
    while (atomic_flag_test_and_set_explicit(&ae_plugin_table_lock, memory_order_acquire)) {
    }
}

static inline void ae_plugin_table_release(void) {
    atomic_flag_clear_explicit(&ae_plugin_table_lock, memory_order_release);
}

static inline size_t ae_plugin_text_length(const char *text) {
    const size_t limit = AE_PLUGIN_RESULT_LIMIT;
    size_t length = 0;
    while (length <= limit && text[length]) length++;
    return length;
}

static inline int ae_plugin_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_PLUGIN_MAX_SLOTS) return -1;
    if (!ae_plugin_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}

static inline char *ae_plugin_cstr(ae_str text) {
    char *out = (char *)ae_alloc_try((size_t)text.len + 1u);
    if (!out) ae_trap("out of memory");
    if (text.len > 0) memcpy(out, text.ptr, (size_t)text.len);
    out[text.len] = 0;
    return out;
}

#ifndef _WIN32
static int ae_plugin_timeout_ms(void) {
    const char *raw = getenv("AE_PLUGIN_TIMEOUT_MS");
    if (!raw || !*raw) return AE_PLUGIN_DEFAULT_TIMEOUT_MS;
    char *end = NULL;
    errno = 0;
    const long value = strtol(raw, &end, 10);
    if (errno != 0 || end == raw || *end || value < 1 || value > 3600000) {
        return AE_PLUGIN_DEFAULT_TIMEOUT_MS;
    }
    return (int)value;
}

static int ae_plugin_wait_fd(int fd, short events, int64_t deadline) {
    for (;;) {
        int wait_ms = -1;
        if (deadline > 0) {
            const int64_t remaining = deadline - ae_mono_ms();
            if (remaining <= 0) return 0;
            wait_ms = remaining > INT_MAX ? INT_MAX : (int)remaining;
        }
        struct pollfd item;
        item.fd = fd;
        item.events = events;
        item.revents = 0;
        const int ready = poll(&item, 1, wait_ms);
        if (ready < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (ready == 0) return 0;
        if (item.revents & events) return 1;
        if (item.revents & (POLLERR | POLLHUP | POLLNVAL)) return -1;
    }
}

static int ae_plugin_write_fd(int fd, const void *data, size_t length, int64_t deadline) {
    const char *cursor = (const char *)data;
    while (length > 0) {
        if (ae_plugin_wait_fd(fd, POLLOUT, deadline) != 1) return -1;
        const ssize_t wrote = write(fd, cursor, length);
        if (wrote < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        cursor += (size_t)wrote;
        length -= (size_t)wrote;
    }
    return 0;
}

static int ae_plugin_read_fd(int fd, void *data, size_t length, int64_t deadline) {
    char *cursor = (char *)data;
    while (length > 0) {
        if (ae_plugin_wait_fd(fd, POLLIN, deadline) != 1) return -1;
        const ssize_t got = read(fd, cursor, length);
        if (got < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (got == 0) return 0;
        cursor += (size_t)got;
        length -= (size_t)got;
    }
    return 1;
}

static int ae_plugin_worker_send(int fd, uint32_t status, const char *text) {
    const size_t length = text ? strlen(text) : 0;
    if (length > AE_PLUGIN_RESULT_LIMIT) return -1;
    uint32_t header[2];
    header[0] = status;
    header[1] = (uint32_t)length;
    if (ae_plugin_write_fd(fd, header, sizeof header, 0) != 0) return -1;
    if (length > 0 && ae_plugin_write_fd(fd, text, length, 0) != 0) return -1;
    return 0;
}

static int ae_plugin_worker_main(const char *cmd_arg, const char *resp_arg, const char *path) {
    char *end = NULL;
    errno = 0;
    const long cmd_fd = strtol(cmd_arg, &end, 10);
    if (errno != 0 || end == cmd_arg || *end || cmd_fd < 0 || cmd_fd > INT_MAX) return 2;
    errno = 0;
    const long resp_fd = strtol(resp_arg, &end, 10);
    if (errno != 0 || end == resp_arg || *end || resp_fd < 0 || resp_fd > INT_MAX) return 2;
    if (!freopen("/dev/null", "w", stdout)) return 2;
    if (!freopen("/dev/null", "w", stderr)) return 2;
    void *library = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    if (!library) {
        (void)ae_plugin_worker_send((int)resp_fd, 1, "plugin_open: cannot load the shared library");
        return 1;
    }
    int plugin_abi = 1;
    void *abi_raw = dlsym(library, "ae_plugin_abi_version");
    if (abi_raw) {
        int (*abi_version)(void) = NULL;
        memcpy(&abi_version, &abi_raw, sizeof abi_version);
        plugin_abi = abi_version ? abi_version() : 0;
        if (plugin_abi < 1 || plugin_abi > 2) {
            (void)ae_plugin_worker_send((int)resp_fd, 1, "plugin_open: unsupported plugin ABI");
            (void)dlclose(library);
            return 1;
        }
    }
    void *init_raw = dlsym(library, "ae_plugin_init");
    if (init_raw) {
        int (*initialize)(const char *) = NULL;
        memcpy(&initialize, &init_raw, sizeof initialize);
        if (initialize && initialize("") != 0) {
            (void)ae_plugin_worker_send((int)resp_fd, 1, "plugin_open: plugin initialization failed");
            (void)dlclose(library);
            return 1;
        }
    }
    const char *manifest_text = NULL;
    void *manifest_raw = dlsym(library, "ae_plugin_manifest");
    if (manifest_raw) {
        const char *(*manifest_fn)(void) = NULL;
        memcpy(&manifest_fn, &manifest_raw, sizeof manifest_fn);
        if (manifest_fn) manifest_text = manifest_fn();
    }
    char default_manifest[32];
    if (!manifest_text) {
        snprintf(default_manifest, sizeof default_manifest, "{\"abi\":%d}", plugin_abi);
        manifest_text = default_manifest;
    }
    if (ae_plugin_worker_send((int)resp_fd, 0, manifest_text) != 0) {
        (void)dlclose(library);
        return 1;
    }
    void *v2_raw = dlsym(library, "ae_plugin_call_v2");
    for (;;) {
        uint32_t header[2];
        const int got = ae_plugin_read_fd((int)cmd_fd, header, sizeof header, 0);
        if (got == 0) break;
        if (got < 0) break;
        const size_t symbol_len = header[0];
        const size_t input_len = header[1];
        if (symbol_len > AE_PLUGIN_RESULT_LIMIT || input_len > AE_PLUGIN_RESULT_LIMIT) {
            (void)ae_plugin_worker_send((int)resp_fd, 2, "plugin_call: request exceeds 16 MiB");
            continue;
        }
        char *symbol = (char *)malloc(symbol_len + 1);
        char *input = (char *)malloc(input_len + 1);
        if (!symbol || !input) {
            free(symbol);
            free(input);
            (void)ae_plugin_worker_send((int)resp_fd, 2, "plugin_call: out of memory");
            continue;
        }
        if (symbol_len > 0 && ae_plugin_read_fd((int)cmd_fd, symbol, symbol_len, 0) != 1) {
            free(symbol);
            free(input);
            break;
        }
        if (input_len > 0 && ae_plugin_read_fd((int)cmd_fd, input, input_len, 0) != 1) {
            free(symbol);
            free(input);
            break;
        }
        symbol[symbol_len] = 0;
        input[input_len] = 0;
        const char *result = "";
        if (v2_raw) {
            typedef int (*ae_plugin_v2_entry)(const char *, const char *, const char **);
            ae_plugin_v2_entry entry2 = NULL;
            memcpy(&entry2, &v2_raw, sizeof entry2);
            const char *output = NULL;
            const int plugin_status = entry2(symbol, input, &output);
            if (plugin_status != 0) {
                const char *message = output ? output : "plugin_call: plugin reported an error";
                (void)ae_plugin_worker_send((int)resp_fd, 2, message);
                free(symbol);
                free(input);
                continue;
            }
            result = output ? output : "";
        } else {
            void *raw = dlsym(library, symbol);
            if (!raw) {
                free(symbol);
                free(input);
                (void)ae_plugin_worker_send((int)resp_fd, 2, "plugin_call: the export is missing");
                continue;
            }
            typedef const char *(*ae_plugin_entry)(const char *);
            ae_plugin_entry entry = NULL;
            memcpy(&entry, &raw, sizeof entry);
            result = entry(input);
            if (!result) result = "";
        }
        const size_t result_len = ae_plugin_text_length(result);
        if (result_len > AE_PLUGIN_RESULT_LIMIT) {
            free(symbol);
            free(input);
            (void)ae_plugin_worker_send((int)resp_fd, 2, "plugin_call: result exceeds 16 MiB");
            continue;
        }
        uint32_t result_header[2];
        result_header[0] = 0;
        result_header[1] = (uint32_t)result_len;
        int failed = ae_plugin_write_fd((int)resp_fd, result_header, sizeof result_header, 0) != 0;
        if (!failed && result_len > 0) {
            failed = ae_plugin_write_fd((int)resp_fd, result, result_len, 0) != 0;
        }
        free(symbol);
        free(input);
        if (failed) break;
    }
    void *shutdown_raw = dlsym(library, "ae_plugin_shutdown");
    if (shutdown_raw) {
        void (*shutdown)(void) = NULL;
        memcpy(&shutdown, &shutdown_raw, sizeof shutdown);
        if (shutdown) shutdown();
    }
    (void)dlclose(library);
    return 0;
}

static int ae_plugin_worker_hook(int argc, char **argv) {
    if (argc != 5 || strcmp(argv[1], "--ae-plugin-worker") != 0) return -1;
    return ae_plugin_worker_main(argv[2], argv[3], argv[4]);
}

static int ae_plugin_executable_path(char *buffer, size_t capacity) {
    if (capacity == 0) return -1;
    const ssize_t length = readlink("/proc/self/exe", buffer, capacity - 1);
    if (length >= 0) {
        buffer[(size_t)length] = 0;
        return 0;
    }
    if (ae_argv_g && ae_argc_g > 0 && ae_argv_g[0] && ae_argv_g[0][0]) {
        const size_t source = strlen(ae_argv_g[0]);
        if (source >= capacity) return -1;
        memcpy(buffer, ae_argv_g[0], source + 1);
        return 0;
    }
    return -1;
}

static int ae_plugin_read_reply(int fd, uint32_t *status, char **text, size_t *length, int64_t deadline) {
    uint32_t header[2];
    if (ae_plugin_read_fd(fd, header, sizeof header, deadline) != 1) return -1;
    if (header[1] > AE_PLUGIN_RESULT_LIMIT) return -1;
    char *payload = NULL;
    if (header[1] > 0) {
        payload = (char *)malloc((size_t)header[1] + 1u);
        if (!payload) return -1;
        if (ae_plugin_read_fd(fd, payload, header[1], deadline) != 1) {
            free(payload);
            return -1;
        }
        payload[header[1]] = 0;
    }
    *status = header[0];
    *text = payload;
    *length = header[1];
    return 0;
}

static void ae_plugin_stop_slot_locked(int index, int force) {
    ae_plugin_slot *slot = &ae_plugin_slots[index];
    if (!slot->used) return;
    slot->used = 0;
    free(slot->manifest);
    slot->manifest = NULL;
    slot->manifest_len = 0;
    if (slot->cmd_fd >= 0) {
        (void)close(slot->cmd_fd);
        slot->cmd_fd = -1;
    }
    if (slot->resp_fd >= 0) {
        (void)close(slot->resp_fd);
        slot->resp_fd = -1;
    }
    if (slot->pid > 0) {
        if (force) {
            (void)kill((pid_t)slot->pid, SIGKILL);
            int status = 0;
            (void)waitpid((pid_t)slot->pid, &status, 0);
            slot->pid = 0;
            return;
        }
        const int64_t deadline = ae_mono_ms() + 1000;
        int status = 0;
        while (ae_mono_ms() < deadline) {
            const pid_t waited = waitpid((pid_t)slot->pid, &status, WNOHANG);
            if (waited == (pid_t)slot->pid || (waited < 0 && errno != EINTR)) break;
            (void)poll(NULL, 0, 10);
        }
        if (waitpid((pid_t)slot->pid, &status, WNOHANG) == 0) {
            (void)kill((pid_t)slot->pid, SIGKILL);
            (void)waitpid((pid_t)slot->pid, &status, 0);
        }
        slot->pid = 0;
    }
}

static void ae_plugin_cleanup(void) {
    ae_plugin_table_acquire();
    for (int i = 0; i < AE_PLUGIN_MAX_SLOTS; i++) {
        if (ae_plugin_slots[i].used) ae_plugin_stop_slot_locked(i, 1);
    }
    ae_plugin_table_release();
}

static atomic_flag ae_plugin_cleanup_registered AE_PLUGIN_UNUSED = ATOMIC_FLAG_INIT;

static void ae_plugin_register_cleanup(void) {
    if (!atomic_flag_test_and_set_explicit(&ae_plugin_cleanup_registered, memory_order_acquire)) {
        (void)atexit(ae_plugin_cleanup);
    }
}
#else
static int ae_plugin_worker_hook(int argc, char **argv) {
    (void)argc;
    (void)argv;
    return -1;
}
#endif

static inline int64_t ae_plugin_open(ae_str path, size_t line, size_t column) {
    ae_plugin_table_acquire();
    int index = -1;
    for (int i = 0; i < AE_PLUGIN_MAX_SLOTS; i++) {
        if (!ae_plugin_slots[i].used) { index = i; break; }
    }
    if (index < 0) {
        ae_plugin_table_release();
        ae_fail_at("plugin_open: too many loaded plugins", line, column);
    }
#ifdef _WIN32
    void *library = NULL;
    wchar_t *wide = ae_path_wide(path);
    if (wide) {
        library = LoadLibraryW(wide);
        free(wide);
    }
    if (!library) {
        ae_plugin_table_release();
        ae_fail_at("plugin_open: cannot load the shared library", line, column);
    }
    ae_plugin_slots[index].library = library;
    ae_plugin_slots[index].used = 1;
    ae_plugin_table_release();
    return (int64_t)(index + 1);
#else
    char executable[4096];
    if (ae_plugin_executable_path(executable, sizeof executable) != 0) {
        ae_plugin_table_release();
        ae_fail_at("plugin_open: cannot determine the host executable", line, column);
    }
    char *name = ae_plugin_cstr(path);
    int command_pipe[2] = { -1, -1 };
    int response_pipe[2] = { -1, -1 };
    if (pipe(command_pipe) != 0 || pipe(response_pipe) != 0) {
        free(name);
        if (command_pipe[0] >= 0) { close(command_pipe[0]); close(command_pipe[1]); }
        if (response_pipe[0] >= 0) { close(response_pipe[0]); close(response_pipe[1]); }
        ae_plugin_table_release();
        ae_fail_at("plugin_open: cannot create worker pipes", line, column);
    }
    (void)fcntl(command_pipe[0], F_SETFD, FD_CLOEXEC);
    (void)fcntl(command_pipe[1], F_SETFD, FD_CLOEXEC);
    (void)fcntl(response_pipe[0], F_SETFD, FD_CLOEXEC);
    (void)fcntl(response_pipe[1], F_SETFD, FD_CLOEXEC);
    const pid_t child = fork();
    if (child < 0) {
        free(name);
        close(command_pipe[0]);
        close(command_pipe[1]);
        close(response_pipe[0]);
        close(response_pipe[1]);
        ae_plugin_table_release();
        ae_fail_at("plugin_open: cannot start the plugin worker", line, column);
    }
    if (child == 0) {
        close(command_pipe[1]);
        close(response_pipe[0]);
        char command_arg[32];
        char response_arg[32];
        snprintf(command_arg, sizeof command_arg, "%d", command_pipe[0]);
        snprintf(response_arg, sizeof response_arg, "%d", response_pipe[1]);
        (void)fcntl(command_pipe[0], F_SETFD, 0);
        (void)fcntl(response_pipe[1], F_SETFD, 0);
        char *arguments[] = {
            executable,
            (char *)"--ae-plugin-worker",
            command_arg,
            response_arg,
            name,
            NULL,
        };
        if (strchr(executable, '/')) execv(executable, arguments);
        else execvp(executable, arguments);
        _exit(127);
    }
    close(command_pipe[0]);
    close(response_pipe[1]);
    free(name);
    ae_plugin_slots[index].cmd_fd = command_pipe[1];
    ae_plugin_slots[index].resp_fd = response_pipe[0];
    ae_plugin_slots[index].pid = (int64_t)child;
    ae_plugin_slots[index].used = 1;
    ae_plugin_register_cleanup();
    uint32_t status = 1;
    char *detail = NULL;
    size_t detail_len = 0;
    const int64_t deadline = ae_mono_ms() + ae_plugin_timeout_ms();
    if (ae_plugin_read_reply(response_pipe[0], &status, &detail, &detail_len, deadline) != 0
        || status != 0) {
        const char *message = detail && detail_len > 0 ? detail : "plugin_open: worker did not initialize";
        char copy[256];
        snprintf(copy, sizeof copy, "%s", message);
        free(detail);
        ae_plugin_stop_slot_locked(index, 1);
        ae_plugin_table_release();
        ae_fail_at(copy, line, column);
    }
    ae_plugin_slots[index].manifest = detail;
    ae_plugin_slots[index].manifest_len = detail_len;
    ae_plugin_table_release();
    return (int64_t)(index + 1);
#endif
}

static inline ae_str ae_plugin_call(int64_t handle, ae_str symbol, ae_str input, size_t line, size_t column) {
    ae_plugin_table_acquire();
    const int index = ae_plugin_slot_of(handle);
    if (index < 0) {
        ae_plugin_table_release();
        ae_fail_at("plugin_call on a closed handle", line, column);
    }
    if (symbol.len == 9 && memcmp(symbol.ptr, "@manifest", 9) == 0) {
#ifdef _WIN32
        const char *text = "{\"abi\":1}";
        const size_t length = strlen(text);
#else
        const char *text = ae_plugin_slots[index].manifest ? ae_plugin_slots[index].manifest : "{\"abi\":1}";
        const size_t length = ae_plugin_slots[index].manifest ? ae_plugin_slots[index].manifest_len : strlen(text);
#endif
        ae_str out = ae_str_alloc_copy(text, (int64_t)length);
        ae_plugin_table_release();
        return out;
    }
#ifdef _WIN32
    char *name = ae_plugin_cstr(symbol);
    char *argument = ae_plugin_cstr(input);
    void *raw = GetProcAddress(ae_plugin_slots[index].library, name);
    if (!raw) {
        free(name);
        free(argument);
        ae_plugin_table_release();
        ae_fail_at("plugin_call: the export is missing", line, column);
    }
    typedef const char *(*ae_plugin_entry)(const char *);
    ae_plugin_entry entry = NULL;
    memcpy(&entry, &raw, sizeof entry);
    const char *result = entry(argument);
    if (!result) result = "";
    const size_t length = ae_plugin_text_length(result);
    if (length > AE_PLUGIN_RESULT_LIMIT) {
        free(name);
        free(argument);
        ae_plugin_table_release();
        ae_fail_at("plugin_call: result exceeds 16 MiB", line, column);
    }
    ae_str out = ae_str_alloc_copy(result, (int64_t)length);
    free(name);
    free(argument);
    ae_plugin_table_release();
    return out;
#else
    if (symbol.len < 0 || input.len < 0
        || (uint64_t)symbol.len > AE_PLUGIN_RESULT_LIMIT
        || (uint64_t)input.len > AE_PLUGIN_RESULT_LIMIT) {
        ae_plugin_table_release();
        ae_fail_at("plugin_call: request exceeds 16 MiB", line, column);
    }
    uint32_t request[2];
    request[0] = (uint32_t)symbol.len;
    request[1] = (uint32_t)input.len;
    const int64_t deadline = ae_mono_ms() + ae_plugin_timeout_ms();
    int failed = ae_plugin_write_fd(ae_plugin_slots[index].cmd_fd, request, sizeof request, deadline) != 0;
    if (!failed && symbol.len > 0) {
        failed = ae_plugin_write_fd(ae_plugin_slots[index].cmd_fd, symbol.ptr, (size_t)symbol.len, deadline) != 0;
    }
    if (!failed && input.len > 0) {
        failed = ae_plugin_write_fd(ae_plugin_slots[index].cmd_fd, input.ptr, (size_t)input.len, deadline) != 0;
    }
    uint32_t status = 2;
    char *detail = NULL;
    size_t detail_len = 0;
    if (!failed) {
        failed = ae_plugin_read_reply(ae_plugin_slots[index].resp_fd, &status, &detail, &detail_len, deadline) != 0;
    }
    if (failed || status != 0) {
        const char *message = failed
            ? "plugin_call: the isolated worker terminated or timed out"
            : (detail && detail_len > 0 ? detail : "plugin_call: worker rejected the request");
        char copy[256];
        snprintf(copy, sizeof copy, "%s", message);
        free(detail);
        ae_plugin_stop_slot_locked(index, 1);
        ae_plugin_table_release();
        ae_fail_at(copy, line, column);
    }
    ae_str out = ae_str_alloc_copy(detail ? detail : "", (int64_t)detail_len);
    free(detail);
    ae_plugin_table_release();
    return out;
#endif
}

static inline int64_t ae_plugin_close(int64_t handle, size_t line, size_t column) {
    (void)line;
    (void)column;
    ae_plugin_table_acquire();
    const int index = ae_plugin_slot_of(handle);
    if (index < 0) {
        ae_plugin_table_release();
        return 0;
    }
#ifdef _WIN32
    void *library = ae_plugin_slots[index].library;
    ae_plugin_slots[index].library = NULL;
    ae_plugin_slots[index].used = 0;
    ae_plugin_table_release();
    (void)FreeLibrary(library);
#else
    ae_plugin_stop_slot_locked(index, 0);
    ae_plugin_table_release();
#endif
    return 0;
}

static inline int ae_net_tcp_os_sendto(ae_net_tcp_socket fd, uint32_t addr_host_order, uint16_t port, const char *data, int64_t len) {
    ae_net_tcp_addr address;
    memset(&address, 0, sizeof address);
#ifdef _WIN32
    address.family = 2;
    address.port = (uint16_t)((port >> 8) | (port << 8));
    address.addr = (uint32_t)(((addr_host_order & 0x000000ffu) << 24) | ((addr_host_order & 0x0000ff00u) << 8) | ((addr_host_order & 0x00ff0000u) >> 8) | ((addr_host_order & 0xff000000u) >> 24));
    return ae_net_tcp_os_sendto_fn(fd, data, (int)len, 0, &address, (int)sizeof address);
#else
    address.sin_family = AF_INET;
    address.sin_port = htons(port);
    address.sin_addr.s_addr = htonl(addr_host_order);
    return (int)sendto(fd, data, (size_t)len, 0, (const struct sockaddr *)&address, sizeof address);
#endif
}
static inline int64_t ae_net_tcp_os_recvfrom(ae_net_tcp_socket fd, char *data, int64_t len) {
#ifdef _WIN32
    return (int64_t)ae_net_tcp_os_recvfrom_fn(fd, data, (int)len, 0, NULL, NULL);
#else
    return (int64_t)recvfrom(fd, data, (size_t)len, 0, NULL, NULL);
#endif
}
// Terminal raw mode and single-key reads. Windows flips the console mode
// bits and enables virtual-terminal input/output; Linux uses termios. A read
// returns the bytes that arrived (one key, or a whole escape sequence), or an
// empty string on timeout and end of input.
#define AE_TERM_STDIN 0xFFFFFFF6u
#define AE_TERM_STDOUT 0xFFFFFFF5u

#if defined(__GNUC__) || defined(__clang__)
#define AE_TERM_UNUSED __attribute__((unused))
#else
#define AE_TERM_UNUSED
#endif
#ifdef _WIN32
extern int DeviceIoControl(void *device, unsigned long code, void *in, unsigned long in_size, void *out, unsigned long out_size, unsigned long *returned, void *overlapped);
extern unsigned long GetFinalPathNameByHandleW(void *handle, wchar_t *path, unsigned long capacity, unsigned long flags);
extern unsigned char CreateSymbolicLinkW(const wchar_t *link, const wchar_t *target, unsigned long flags);
extern unsigned long GetLastError(void);
extern void *GetStdHandle(unsigned long which);
extern int GetConsoleMode(void *handle, unsigned long *mode);
extern int SetConsoleMode(void *handle, unsigned long mode);
extern int SetConsoleCtrlHandler(int (__stdcall *handler)(unsigned long), int add);
extern int PeekConsoleInputW(void *handle, void *records, unsigned long length, unsigned long *read);
extern int ReadConsoleInputW(void *handle, void *records, unsigned long length, unsigned long *read);
extern unsigned long WaitForSingleObject(void *handle, unsigned long ms);
extern int ReadFile(void *handle, void *buffer, unsigned long bytes, unsigned long *read, void *overlapped);
static unsigned long ae_term_saved_mode AE_TERM_UNUSED = 0;
static unsigned long ae_term_saved_out_mode AE_TERM_UNUSED = 0;
static int ae_term_saved_in_valid AE_TERM_UNUSED = 0;
static int ae_term_saved_out_valid AE_TERM_UNUSED = 0;
static volatile int ae_term_raw_active AE_TERM_UNUSED = 0;
#else
#include <termios.h>
#include <sys/select.h>
#include <sys/ioctl.h>
#include <execinfo.h>
static struct termios ae_term_saved_termios AE_TERM_UNUSED;
static const int ae_term_signals[] AE_TERM_UNUSED = { SIGINT, SIGTERM, SIGHUP, SIGQUIT };
static struct sigaction ae_term_previous_actions[4] AE_TERM_UNUSED;
static unsigned char ae_term_signal_installed[4] AE_TERM_UNUSED;
static volatile sig_atomic_t ae_term_raw_active AE_TERM_UNUSED = 0;
#endif
static int ae_term_guard_installed AE_TERM_UNUSED = 0;

static void ae_term_restore_modes(void) {
#ifdef _WIN32
    if (!ae_term_raw_active) return;
    if (ae_term_saved_in_valid) {
        void *input = GetStdHandle(AE_TERM_STDIN);
        (void)SetConsoleMode(input, ae_term_saved_mode);
    }
    if (ae_term_saved_out_valid) {
        void *output = GetStdHandle(AE_TERM_STDOUT);
        (void)SetConsoleMode(output, ae_term_saved_out_mode);
    }
    ae_term_saved_in_valid = 0;
    ae_term_saved_out_valid = 0;
    ae_term_raw_active = 0;
#else
    if (!ae_term_raw_active) return;
    (void)tcsetattr(0, TCSANOW, &ae_term_saved_termios);
    ae_term_raw_active = 0;
#endif
}

static void ae_term_restore_atexit(void) {
    ae_term_restore_modes();
}

#ifdef _WIN32
static int __stdcall ae_term_console_ctrl(unsigned long control_type) {
    (void)control_type;
    ae_term_restore_modes();
    return 0;
}
#else
static void ae_term_restore_signal_handlers(void) {
    for (int i = 0; i < 4; i++) {
        if (ae_term_signal_installed[i]) {
            (void)sigaction(ae_term_signals[i], &ae_term_previous_actions[i], NULL);
            ae_term_signal_installed[i] = 0;
        }
    }
}

static void ae_term_termination_handler(int sig) {
    ae_term_restore_modes();
    for (int i = 0; i < 4; i++) {
        if (ae_term_signals[i] == sig && ae_term_signal_installed[i]) {
            (void)sigaction(sig, &ae_term_previous_actions[i], NULL);
            ae_term_signal_installed[i] = 0;
            break;
        }
    }
    sigset_t unblock;
    sigemptyset(&unblock);
    sigaddset(&unblock, sig);
    (void)sigprocmask(SIG_UNBLOCK, &unblock, NULL);
    raise(sig);
    _Exit(128 + sig);
}

static void ae_term_install_signal_handlers(void) {
    for (int i = 0; i < 4; i++) {
        if (ae_term_signal_installed[i]) continue;
        struct sigaction previous;
        if (sigaction(ae_term_signals[i], NULL, &previous) != 0) continue;
        if (previous.sa_handler == SIG_IGN) {
            ae_term_previous_actions[i] = previous;
            continue;
        }
        struct sigaction action;
        memset(&action, 0, sizeof action);
        action.sa_handler = ae_term_termination_handler;
        sigemptyset(&action.sa_mask);
        if (sigaction(ae_term_signals[i], &action, &ae_term_previous_actions[i]) == 0) {
            ae_term_signal_installed[i] = 1;
        }
    }
}
#endif

static void ae_term_ensure_guards(void) {
    if (ae_term_guard_installed) return;
    ae_term_guard_installed = 1;
    atexit(ae_term_restore_atexit);
#ifdef _WIN32
    (void)SetConsoleCtrlHandler(ae_term_console_ctrl, 1);
#else
    ae_term_install_signal_handlers();
#endif
}

static inline int64_t ae_term_raw_on(size_t line, size_t column) {
    (void)line;
    (void)column;
#ifdef _WIN32
    void *input = GetStdHandle(AE_TERM_STDIN);
    unsigned long mode = 0;
    if (!GetConsoleMode(input, &mode)) return 0;
    const int was_active = ae_term_raw_active != 0;
    if (!was_active) {
        ae_term_saved_mode = mode;
        ae_term_saved_in_valid = 1;
    }
    ae_term_ensure_guards();
    if (!was_active) ae_term_raw_active = 1;
    unsigned long raw = (mode | 0x0008u | 0x0080u | 0x0200u)
        & ~(0x0001u | 0x0002u | 0x0004u | 0x0040u);
    if (!SetConsoleMode(input, raw)) {
        if (!was_active) ae_term_raw_active = 0;
        return 0;
    }
    void *output = GetStdHandle(AE_TERM_STDOUT);
    unsigned long out_mode = 0;
    if (GetConsoleMode(output, &out_mode)) {
        if (!was_active) {
            ae_term_saved_out_mode = out_mode;
            ae_term_saved_out_valid = 1;
        }
        (void)SetConsoleMode(output, out_mode | 0x0004u); // ENABLE_VIRTUAL_TERMINAL_PROCESSING
    }
    return 1;
#else
    struct termios saved;
    if (tcgetattr(0, &saved) != 0) return 0;
    const int was_active = ae_term_raw_active != 0;
    if (!was_active) ae_term_saved_termios = saved;
    ae_term_ensure_guards();
    if (!was_active) ae_term_raw_active = 1;
    struct termios raw = saved;
    raw.c_iflag &= (tcflag_t)~(BRKINT | ICRNL | INPCK | ISTRIP | IXON);
    raw.c_oflag &= (tcflag_t)~OPOST;
    raw.c_cflag |= (tcflag_t)CS8;
    raw.c_lflag &= (tcflag_t)~(ECHO | ECHONL | ICANON | IEXTEN | ISIG);
    raw.c_cc[VMIN] = 1;
    raw.c_cc[VTIME] = 0;
    if (tcsetattr(0, TCSANOW, &raw) != 0) {
        if (!was_active) ae_term_raw_active = 0;
        return 0;
    }
    return 1;
#endif
}

static inline int64_t ae_term_raw_off(size_t line, size_t column) {
    (void)line;
    (void)column;
#ifdef _WIN32
    if (!ae_term_raw_active) return 0;
    ae_term_restore_modes();
    return 1;
#else
    if (!ae_term_raw_active) return 0;
    ae_term_restore_modes();
    ae_term_restore_signal_handlers();
    return 1;
#endif
}

#ifdef _WIN32
typedef struct ae_console_screen_buffer_info {
    short size_x;
    short size_y;
    short cursor_x;
    short cursor_y;
    unsigned short attributes;
    short left;
    short top;
    short right;
    short bottom;
    short max_x;
    short max_y;
} ae_console_screen_buffer_info;
extern __declspec(dllimport) int GetConsoleScreenBufferInfo(void *handle, ae_console_screen_buffer_info *info);
#endif

static inline int64_t ae_term_cols(size_t line, size_t column) {
    (void)line;
    (void)column;
#ifdef _WIN32
    void *output = GetStdHandle(AE_TERM_STDOUT);
    ae_console_screen_buffer_info info;
    if (!GetConsoleScreenBufferInfo(output, &info)) return 0;
    const int width = (int)info.right - (int)info.left + 1;
    return width > 0 ? (int64_t)width : 0;
#else
    struct winsize ws;
    if (ioctl(1, TIOCGWINSZ, &ws) != 0) return 0;
    return (int64_t)ws.ws_col;
#endif
}

static inline int64_t ae_term_rows(size_t line, size_t column) {
    (void)line;
    (void)column;
#ifdef _WIN32
    void *output = GetStdHandle(AE_TERM_STDOUT);
    ae_console_screen_buffer_info info;
    if (!GetConsoleScreenBufferInfo(output, &info)) return 0;
    const int height = (int)info.bottom - (int)info.top + 1;
    return height > 0 ? (int64_t)height : 0;
#else
    struct winsize ws;
    if (ioctl(1, TIOCGWINSZ, &ws) != 0) return 0;
    return (int64_t)ws.ws_row;
#endif
}

#ifndef _WIN32
static volatile sig_atomic_t ae_term_sigwinch_flag = 0;
static int ae_term_sigwinch_installed = 0;
static void ae_term_on_sigwinch(int sig) {
    (void)sig;
    ae_term_sigwinch_flag = 1;
}
#endif

int64_t ae_term_resize_pending_ffi(void) {
#ifdef _WIN32
    void *input = GetStdHandle(AE_TERM_STDIN);
    typedef struct ae_console_input_record {
        unsigned short event_type;
        unsigned short reserved;
        unsigned char payload[16];
    } ae_console_input_record;
    ae_console_input_record record;
    unsigned long got = 0;
    if (PeekConsoleInputW(input, &record, 1, &got) && got == 1 && record.event_type == 0x0004u) {
        (void)ReadConsoleInputW(input, &record, 1, &got);
        return got == 1 ? 1 : 0;
    }
#else
    if (!ae_term_sigwinch_installed) {
        struct sigaction sa;
        memset(&sa, 0, sizeof sa);
        sa.sa_handler = ae_term_on_sigwinch;
        sa.sa_flags = SA_RESTART;
        sigaction(SIGWINCH, &sa, NULL);
        ae_term_sigwinch_installed = 1;
    }
    if (ae_term_sigwinch_flag) {
        ae_term_sigwinch_flag = 0;
        return 1;
    }
#endif
    return 0;
}

static inline ae_str ae_term_read_key(int64_t timeout_ms, size_t line, size_t column) {
    (void)line;
    (void)column;
    char buffer[64];
#ifdef _WIN32
    void *input = GetStdHandle(AE_TERM_STDIN);
    if (!input || input == (void *)(uintptr_t)-1) return ae_str_from_parts("", 0, false);
    unsigned long mode = 0;
    // Console and redirected-pipe handles need different readiness probing.
    if (GetConsoleMode(input, &mode)) {
        const unsigned long wait = timeout_ms < 0 ? 0xFFFFFFFFu
            : timeout_ms >= 0xFFFFFFFE ? 0xFFFFFFFEu : (unsigned long)timeout_ms;
        if (WaitForSingleObject(input, wait) != 0) return ae_str_from_parts("", 0, false);
        unsigned long got = 0;
        if (!ReadFile(input, buffer, (unsigned long)sizeof buffer, &got, NULL) || got == 0) {
            return ae_str_from_parts("", 0, false);
        }
        char *out = (char *)ae_alloc_try((size_t)got);
        if (!out) ae_trap("out of memory");
        memcpy(out, buffer, (size_t)got);
        return ae_str_from_parts(out, (int64_t)got, true);
    }
    extern int PeekNamedPipe(void *pipe, void *buffer, unsigned long size,
                             unsigned long *read, unsigned long *available,
                             unsigned long *left);
    extern void Sleep(unsigned long ms);
    extern unsigned long long GetTickCount64(void);
    const unsigned long long started = GetTickCount64();
    for (;;) {
        unsigned long available = 0;
        if (!PeekNamedPipe(input, NULL, 0, NULL, &available, NULL)) {
            return ae_str_from_parts("", 0, false);
        }
        if (available > 0) {
            unsigned long request = available < (unsigned long)sizeof buffer
                ? available : (unsigned long)sizeof buffer;
            unsigned long got = 0;
            if (!ReadFile(input, buffer, request, &got, NULL) || got == 0) {
                return ae_str_from_parts("", 0, false);
            }
            char *out = (char *)ae_alloc_try((size_t)got);
            if (!out) ae_trap("out of memory");
            memcpy(out, buffer, (size_t)got);
            return ae_str_from_parts(out, (int64_t)got, true);
        }
        if (timeout_ms == 0) return ae_str_from_parts("", 0, false);
        unsigned long pause_ms = 10;
        if (timeout_ms > 0) {
            const unsigned long long elapsed = GetTickCount64() - started;
            if (elapsed >= (unsigned long long)timeout_ms) {
                return ae_str_from_parts("", 0, false);
            }
            const unsigned long long remaining = (unsigned long long)timeout_ms - elapsed;
            if (remaining < (unsigned long long)pause_ms) pause_ms = (unsigned long)remaining;
        }
        Sleep(pause_ms);
    }
#else
    fd_set set;
    FD_ZERO(&set);
    FD_SET(0, &set);
    struct timeval limit;
    struct timeval *limit_ptr = NULL;
    if (timeout_ms >= 0) {
        limit.tv_sec = (time_t)(timeout_ms / 1000);
        limit.tv_usec = (suseconds_t)((timeout_ms % 1000) * 1000);
        limit_ptr = &limit;
    }
    if (select(1, &set, NULL, NULL, limit_ptr) <= 0) return ae_str_from_parts("", 0, false);
    const ssize_t got = read(0, buffer, sizeof buffer);
    if (got <= 0) return ae_str_from_parts("", 0, false);
    char *out = (char *)ae_alloc_try((size_t)got);
    if (!out) ae_trap("out of memory");
    memcpy(out, buffer, (size_t)got);
    return ae_str_from_parts(out, (int64_t)got, true);
#endif
}

// Subprocess sessions with three independent streams. Each child gets its
// own stdin pipe and one reader thread per output pipe, so reading stdout
// never blocks on a child that is filling stderr. The child runs in its own
// process group, which `proc_kill` signals as a whole.
#ifndef _WIN32
#include <sys/wait.h>
#include <signal.h>
#include <fcntl.h>
#include <threads.h>
#include <poll.h>

typedef struct ae_proc_stream {
    int fd;
    char *data;
    size_t len;
    size_t cap;
    size_t pos;
    int eof;
    _Atomic int stopping;
    mtx_t lock;
    cnd_t cond;
} ae_proc_stream;

typedef struct ae_proc_slot {
    int used;
    int pty;
    pid_t pid;
    int stdin_fd;
    ae_proc_stream out;
    ae_proc_stream err;
    thrd_t out_thread;
    thrd_t err_thread;
    int out_thread_valid;
    int err_thread_valid;
    int waited;
    int status;
} ae_proc_slot;

#define AE_PROC_MAX_SLOTS 32
#if defined(__GNUC__) || defined(__clang__)
#define AE_PROC_UNUSED __attribute__((unused))
#else
#define AE_PROC_UNUSED
#endif
static ae_proc_slot ae_proc_slots[AE_PROC_MAX_SLOTS] AE_PROC_UNUSED;

#define AE_PROC_BUFFER_LIMIT (1024u * 1024u)

static int ae_proc_reader(void *arg) {
    ae_proc_stream *stream = (ae_proc_stream *)arg;
    char buffer[8192];
    for (;;) {
        if (atomic_load_explicit(&stream->stopping, memory_order_acquire)) break;
        struct pollfd ready;
        ready.fd = stream->fd;
        ready.events = POLLIN;
        ready.revents = 0;
        const int polled = poll(&ready, 1, 100);
        if (polled < 0) {
            if (errno == EINTR) continue;
            break;
        }
        if (polled == 0) continue;
        const ssize_t got = read(stream->fd, buffer, sizeof buffer);
        if (got < 0 && errno == EINTR) continue;
        mtx_lock(&stream->lock);
        if (got > 0) {
            while (stream->len - stream->pos >= AE_PROC_BUFFER_LIMIT
                   && !atomic_load_explicit(&stream->stopping, memory_order_acquire)) {
                cnd_wait(&stream->cond, &stream->lock);
            }
            if (atomic_load_explicit(&stream->stopping, memory_order_acquire)) {
                mtx_unlock(&stream->lock);
                break;
            }
            if (stream->pos > 0 && stream->len + (size_t)got > stream->cap) {
                const size_t remaining = stream->len - stream->pos;
                if (remaining > 0) memmove(stream->data, stream->data + stream->pos, remaining);
                stream->len = remaining;
                stream->pos = 0;
            }
            const size_t need = stream->len + (size_t)got;
            if (need > stream->cap) {
                size_t cap = stream->cap == 0 ? 8192 : stream->cap;
                while (cap < need) cap *= 2;
                char *grown = (char *)realloc(stream->data, cap);
                if (!grown) {
                    stream->eof = 1;
                    cnd_broadcast(&stream->cond);
                    mtx_unlock(&stream->lock);
                    break;
                }
                stream->data = grown;
                stream->cap = cap;
            }
            memcpy(stream->data + stream->len, buffer, (size_t)got);
            stream->len = need;
            cnd_broadcast(&stream->cond);
            mtx_unlock(&stream->lock);
        } else {
            stream->eof = 1;
            cnd_broadcast(&stream->cond);
            mtx_unlock(&stream->lock);
            break;
        }
    }
    return 0;
}

static int ae_proc_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_PROC_MAX_SLOTS) return -1;
    if (!ae_proc_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}

static void ae_proc_release_slot(ae_proc_slot *slot) {
    atomic_store_explicit(&slot->out.stopping, 1, memory_order_release);
    atomic_store_explicit(&slot->err.stopping, 1, memory_order_release);
    mtx_lock(&slot->out.lock);
    cnd_broadcast(&slot->out.cond);
    mtx_unlock(&slot->out.lock);
    mtx_lock(&slot->err.lock);
    cnd_broadcast(&slot->err.cond);
    mtx_unlock(&slot->err.lock);
    if (slot->out_thread_valid) (void)thrd_join(slot->out_thread, NULL);
    if (slot->err_thread_valid) (void)thrd_join(slot->err_thread, NULL);
    if (slot->out.fd >= 0) close(slot->out.fd);
    if (slot->err.fd >= 0) close(slot->err.fd);
    if (slot->stdin_fd >= 0) close(slot->stdin_fd);
    mtx_destroy(&slot->out.lock);
    cnd_destroy(&slot->out.cond);
    mtx_destroy(&slot->err.lock);
    cnd_destroy(&slot->err.cond);
    free(slot->out.data);
    free(slot->err.data);
    memset(slot, 0, sizeof *slot);
}
#endif

#ifdef _WIN32
typedef struct {
    unsigned long cb;
    wchar_t *lpReserved;
    wchar_t *lpDesktop;
    wchar_t *lpTitle;
    unsigned long dwX;
    unsigned long dwY;
    unsigned long dwXSize;
    unsigned long dwYSize;
    unsigned long dwXCountChars;
    unsigned long dwYCountChars;
    unsigned long dwFillAttribute;
    unsigned long dwFlags;
    unsigned short wShowWindow;
    unsigned short cbReserved2;
    unsigned char *lpReserved2;
    void *hStdInput;
    void *hStdOutput;
    void *hStdError;
} ae_proc_win_startup_info;
typedef struct {
    ae_proc_win_startup_info base;
    void *attribute_list;
} ae_proc_win_startup_info_ex;
typedef struct {
    void *hProcess;
    void *hThread;
    unsigned long process_id;
    unsigned long thread_id;
} ae_proc_win_process_info;
typedef struct {
    short x;
    short y;
} ae_proc_win_coord;
typedef struct {
    unsigned long length;
    void *descriptor;
    int inherit;
} ae_proc_win_security_attributes;

struct _RTL_SRWLOCK;
struct _RTL_CONDITION_VARIABLE;
struct _SECURITY_ATTRIBUTES;
extern void InitializeSRWLock(struct _RTL_SRWLOCK *lock);
extern void AcquireSRWLockExclusive(struct _RTL_SRWLOCK *lock);
extern void ReleaseSRWLockExclusive(struct _RTL_SRWLOCK *lock);
extern void InitializeConditionVariable(struct _RTL_CONDITION_VARIABLE *cv);
extern int SleepConditionVariableSRW(struct _RTL_CONDITION_VARIABLE *cv, struct _RTL_SRWLOCK *lock, unsigned long ms, unsigned long flags);
extern void WakeAllConditionVariable(struct _RTL_CONDITION_VARIABLE *cv);
extern void Sleep(unsigned long ms);
extern int CreatePipe(void **read_pipe, void **write_pipe, void *attributes, unsigned long size);
extern int SetHandleInformation(void *object, unsigned long mask, unsigned long flags);
extern int PeekNamedPipe(void *pipe, void *buffer, unsigned long size, unsigned long *read, unsigned long *available, unsigned long *left);
extern int ReadFile(void *file, void *buffer, unsigned long bytes, unsigned long *read, void *overlapped);
extern int WriteFile(void *file, const void *buffer, unsigned long bytes, unsigned long *written, void *overlapped);
extern void *CreateThread(struct _SECURITY_ATTRIBUTES *attributes, size_t stack, unsigned long (*start)(void *), void *parameter, unsigned long flags, unsigned long *id);
extern int CreateProcessW(wchar_t *application, wchar_t *command, void *process_attributes,
                          void *thread_attributes, int inherit_handles, unsigned long flags,
                          void *environment, wchar_t *directory, void *startup, void *info);
extern void *CreateJobObjectW(void *attributes, const wchar_t *name);
extern int AssignProcessToJobObject(void *job, void *process);
extern int TerminateJobObject(void *job, unsigned int exit_code);
extern int TerminateProcess(void *process, unsigned int exit_code);
extern unsigned long ResumeThread(void *thread);
extern int GetExitCodeProcess(void *process, unsigned long *code);
extern unsigned long WaitForSingleObject(void *handle, unsigned long milliseconds);
extern int CloseHandle(void *handle);
extern unsigned long GetLastError(void);
extern long CreatePseudoConsole(ae_proc_win_coord size, void *input, void *output, unsigned long flags, void **pseudo_console);
extern long ResizePseudoConsole(void *pseudo_console, ae_proc_win_coord size);
extern void ClosePseudoConsole(void *pseudo_console);
extern int InitializeProcThreadAttributeList(void *list, unsigned long count, unsigned long flags, size_t *size);
extern int UpdateProcThreadAttribute(void *list, unsigned long flags, size_t attribute, void *value, size_t size, void *previous, size_t *return_size);
extern void DeleteProcThreadAttributeList(void *list);

#define AE_PROC_WIN_MAX_SLOTS 32
#if defined(__GNUC__) || defined(__clang__)
#define AE_PROC_WIN_UNUSED __attribute__((unused))
#else
#define AE_PROC_WIN_UNUSED
#endif
#define AE_PROC_WIN_BUFFER_LIMIT (1024u * 1024u)
typedef struct {
    void *fd;
    char *data;
    size_t len;
    size_t cap;
    size_t pos;
    int eof;
    _Atomic int stopping;
    _Atomic int discarding;
    void *lock_storage;
    void *cond_storage;
} ae_proc_win_stream;
typedef struct {
    int used;
    int pty;
    int waited;
    int status;
    void *process;
    void *job;
    void *pseudo_console;
    void *stdin_fd;
    ae_proc_win_stream out;
    ae_proc_win_stream err;
    void *out_thread;
    void *err_thread;
} ae_proc_win_slot;
static ae_proc_win_slot ae_proc_win_slots[AE_PROC_WIN_MAX_SLOTS] AE_PROC_WIN_UNUSED;

#define AE_PROC_WIN_LOCK(s) AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&(s)->lock_storage)
#define AE_PROC_WIN_UNLOCK(s) ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&(s)->lock_storage)
#define AE_PROC_WIN_WAIT(s, ms) SleepConditionVariableSRW((struct _RTL_CONDITION_VARIABLE *)&(s)->cond_storage, (struct _RTL_SRWLOCK *)&(s)->lock_storage, (ms), 0)
#define AE_PROC_WIN_WAKE_ALL(s) WakeAllConditionVariable((struct _RTL_CONDITION_VARIABLE *)&(s)->cond_storage)

static void ae_proc_win_stream_init(ae_proc_win_stream *stream, void *fd) {
    memset(stream, 0, sizeof *stream);
    stream->fd = fd;
    stream->eof = fd ? 0 : 1;
    InitializeSRWLock((struct _RTL_SRWLOCK *)&stream->lock_storage);
    InitializeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&stream->cond_storage);
}
static void ae_proc_win_stream_wake(ae_proc_win_stream *stream) {
    AE_PROC_WIN_LOCK(stream);
    AE_PROC_WIN_WAKE_ALL(stream);
    AE_PROC_WIN_UNLOCK(stream);
}
static unsigned long ae_proc_win_reader(void *arg) {
    ae_proc_win_stream *stream = (ae_proc_win_stream *)arg;
    char buffer[8192];
    for (;;) {
        if (atomic_load_explicit(&stream->stopping, memory_order_acquire)) break;
        unsigned long available = 0;
        if (!PeekNamedPipe(stream->fd, NULL, 0, NULL, &available, NULL)) break;
        if (available == 0) {
            Sleep(10);
            continue;
        }
        unsigned long want = available < sizeof buffer ? available : (unsigned long)sizeof buffer;
        unsigned long got = 0;
        if (!ReadFile(stream->fd, buffer, want, &got, NULL) || got == 0) break;
        AE_PROC_WIN_LOCK(stream);
        while (stream->len - stream->pos >= AE_PROC_WIN_BUFFER_LIMIT
               && !atomic_load_explicit(&stream->stopping, memory_order_acquire)
               && !atomic_load_explicit(&stream->discarding, memory_order_acquire)) {
            (void)AE_PROC_WIN_WAIT(stream, 0xFFFFFFFFu);
        }
        if (atomic_load_explicit(&stream->stopping, memory_order_acquire)) {
            AE_PROC_WIN_UNLOCK(stream);
            break;
        }
        if (atomic_load_explicit(&stream->discarding, memory_order_acquire)) {
            stream->len = 0;
            stream->pos = 0;
            AE_PROC_WIN_WAKE_ALL(stream);
            AE_PROC_WIN_UNLOCK(stream);
            continue;
        }
        if (stream->pos > 0 && stream->len + (size_t)got > stream->cap) {
            const size_t remaining = stream->len - stream->pos;
            if (remaining > 0) memmove(stream->data, stream->data + stream->pos, remaining);
            stream->len = remaining;
            stream->pos = 0;
        }
        const size_t need = stream->len + (size_t)got;
        if (need > stream->cap) {
            size_t cap = stream->cap == 0 ? 8192 : stream->cap;
            while (cap < need) cap *= 2;
            char *grown = (char *)realloc(stream->data, cap);
            if (!grown) {
                stream->eof = 1;
                AE_PROC_WIN_WAKE_ALL(stream);
                AE_PROC_WIN_UNLOCK(stream);
                break;
            }
            stream->data = grown;
            stream->cap = cap;
        }
        memcpy(stream->data + stream->len, buffer, (size_t)got);
        stream->len = need;
        AE_PROC_WIN_WAKE_ALL(stream);
        AE_PROC_WIN_UNLOCK(stream);
    }
    AE_PROC_WIN_LOCK(stream);
    stream->eof = 1;
    AE_PROC_WIN_WAKE_ALL(stream);
    AE_PROC_WIN_UNLOCK(stream);
    return 0;
}
static int ae_proc_win_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_PROC_WIN_MAX_SLOTS) return -1;
    if (!ae_proc_win_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}
static void ae_proc_win_release(ae_proc_win_slot *slot) {
    if (slot->pseudo_console) {
        if (slot->out.fd && (!slot->out_thread
            || WaitForSingleObject(slot->out_thread, 0) == 0)) {
            CloseHandle(slot->out.fd);
            slot->out.fd = NULL;
        }
        atomic_store_explicit(&slot->out.discarding, 1, memory_order_release);
        AE_PROC_WIN_LOCK(&slot->out);
        slot->out.len = 0;
        slot->out.pos = 0;
        AE_PROC_WIN_WAKE_ALL(&slot->out);
        AE_PROC_WIN_UNLOCK(&slot->out);
        ClosePseudoConsole(slot->pseudo_console);
        slot->pseudo_console = NULL;
    }
    atomic_store_explicit(&slot->out.stopping, 1, memory_order_release);
    atomic_store_explicit(&slot->err.stopping, 1, memory_order_release);
    ae_proc_win_stream_wake(&slot->out);
    ae_proc_win_stream_wake(&slot->err);
    if (slot->out_thread) {
        (void)WaitForSingleObject(slot->out_thread, 0xFFFFFFFFu);
        CloseHandle(slot->out_thread);
    }
    if (slot->err_thread) {
        (void)WaitForSingleObject(slot->err_thread, 0xFFFFFFFFu);
        CloseHandle(slot->err_thread);
    }
    if (slot->out.fd) CloseHandle(slot->out.fd);
    if (slot->err.fd) CloseHandle(slot->err.fd);
    if (slot->stdin_fd) CloseHandle(slot->stdin_fd);
    if (slot->job) CloseHandle(slot->job);
    if (slot->process) CloseHandle(slot->process);
    free(slot->out.data);
    free(slot->err.data);
    memset(slot, 0, sizeof *slot);
}
static wchar_t *ae_proc_win_command_line(ae_str command) {
    const char *prefix = "cmd.exe /d /s /c \"";
    const size_t prefix_len = strlen(prefix);
    const size_t narrow_len = prefix_len + (size_t)command.len + 1u;
    char *narrow = (char *)malloc(narrow_len + 1u);
    if (!narrow) return NULL;
    memcpy(narrow, prefix, prefix_len);
    if (command.len > 0) memcpy(narrow + prefix_len, command.ptr, (size_t)command.len);
    narrow[narrow_len - 1u] = '"';
    narrow[narrow_len] = 0;
    const int units = MultiByteToWideChar(65001, 0, narrow, (int)narrow_len, NULL, 0);
    wchar_t *wide = NULL;
    if (units > 0) {
        wide = (wchar_t *)malloc(((size_t)units + 1u) * sizeof(wchar_t));
        if (wide && MultiByteToWideChar(65001, 0, narrow, (int)narrow_len, wide, units) == units) {
            wide[units] = 0;
        } else {
            free(wide);
            wide = NULL;
        }
    }
    free(narrow);
    return wide;
}
static int64_t ae_proc_win_spawn(ae_str command, int pty, size_t line, size_t column) {
    int index = -1;
    for (int i = 0; i < AE_PROC_WIN_MAX_SLOTS; i++) {
        if (!ae_proc_win_slots[i].used) { index = i; break; }
    }
    if (index < 0) ae_fail_at("proc_spawn: too many running processes", line, column);
    void *in_read = NULL;
    void *in_write = NULL;
    void *out_read = NULL;
    void *out_write = NULL;
    void *err_read = NULL;
    void *err_write = NULL;
    void *pseudo_console = NULL;
    void *attribute_list = NULL;
    int attribute_list_ready = 0;
    void *job = NULL;
    wchar_t *wide = ae_proc_win_command_line(command);
    if (!wide) ae_fail_at("proc_spawn: invalid command line", line, column);
    ae_proc_win_security_attributes attributes;
    memset(&attributes, 0, sizeof attributes);
    attributes.length = (unsigned long)sizeof attributes;
    attributes.inherit = 1;
    int created = 0;
    if (pty) {
        if (!CreatePipe(&in_read, &in_write, &attributes, 0)
            || !CreatePipe(&out_read, &out_write, &attributes, 0)
            || !SetHandleInformation(in_write, 1u, 0u)
            || !SetHandleInformation(out_read, 1u, 0u)) goto cleanup;
        ae_proc_win_coord size;
        size.x = 80;
        size.y = 24;
        if (CreatePseudoConsole(size, in_read, out_write, 0, &pseudo_console) != 0) goto cleanup;
        CloseHandle(in_read);
        in_read = NULL;
        CloseHandle(out_write);
        out_write = NULL;
        size_t bytes = 0;
        (void)InitializeProcThreadAttributeList(NULL, 1, 0, &bytes);
        if (bytes == 0) goto cleanup;
        attribute_list = malloc(bytes);
        if (!attribute_list || !InitializeProcThreadAttributeList(attribute_list, 1, 0, &bytes)) goto cleanup;
        attribute_list_ready = 1;
        if (!UpdateProcThreadAttribute(attribute_list, 0, 0x00020016u, pseudo_console, sizeof pseudo_console, NULL, NULL)) goto cleanup;
    } else {
        if (!CreatePipe(&in_read, &in_write, &attributes, 0)
            || !CreatePipe(&out_read, &out_write, &attributes, 0)
            || !CreatePipe(&err_read, &err_write, &attributes, 0)
            || !SetHandleInformation(in_write, 1u, 0u)
            || !SetHandleInformation(out_read, 1u, 0u)
            || !SetHandleInformation(err_read, 1u, 0u)) goto cleanup;
    }
    ae_proc_win_startup_info_ex startup_ex;
    memset(&startup_ex, 0, sizeof startup_ex);
    void *startup_ptr = NULL;
    unsigned long creation_flags = 0x00000004ul;
    if (pty) {
        startup_ex.base.cb = (unsigned long)sizeof startup_ex;
        startup_ex.attribute_list = attribute_list;
        startup_ptr = &startup_ex;
        creation_flags |= 0x00080000ul;
    } else {
        startup_ex.base.cb = (unsigned long)sizeof startup_ex.base;
        startup_ex.base.dwFlags = 0x00000100ul;
        startup_ex.base.hStdInput = in_read;
        startup_ex.base.hStdOutput = out_write;
        startup_ex.base.hStdError = err_write;
        startup_ptr = &startup_ex.base;
        creation_flags |= 0x08000000ul;
    }
    ae_proc_win_process_info process;
    memset(&process, 0, sizeof process);
    // ConPTY delivers its console through the process attribute list; inheriting
    // the parent's standard handles would attach the child to the wrong console.
    if (!CreateProcessW(NULL, wide, NULL, NULL, pty ? 0 : 1, creation_flags, NULL, NULL, startup_ptr, &process)) goto cleanup;
    created = 1;
    job = CreateJobObjectW(NULL, NULL);
    if (job && !AssignProcessToJobObject(job, process.hProcess)) {
        CloseHandle(job);
        job = NULL;
    }
    if (ResumeThread(process.hThread) == 0xFFFFFFFFu) {
        (void)TerminateProcess(process.hProcess, 1);
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
        process.hThread = NULL;
        process.hProcess = NULL;
        created = 0;
        goto cleanup;
    }
    CloseHandle(process.hThread);
    process.hThread = NULL;
    if (attribute_list) {
        DeleteProcThreadAttributeList(attribute_list);
        free(attribute_list);
        attribute_list = NULL;
        attribute_list_ready = 0;
    }
    if (!pty) {
        CloseHandle(in_read); in_read = NULL;
        CloseHandle(out_write); out_write = NULL;
        CloseHandle(err_write); err_write = NULL;
    }
    ae_proc_win_slot *slot = &ae_proc_win_slots[index];
    memset(slot, 0, sizeof *slot);
    slot->used = 1;
    slot->pty = pty;
    slot->process = process.hProcess;
    slot->job = job;
    slot->pseudo_console = pseudo_console;
    slot->stdin_fd = in_write;
    slot->status = -1;
    ae_proc_win_stream_init(&slot->out, out_read);
    ae_proc_win_stream_init(&slot->err, pty ? NULL : err_read);
    if (pty) {
        err_read = NULL;
        err_write = NULL;
    }
    slot->out_thread = CreateThread(NULL, 0, ae_proc_win_reader, &slot->out, 0, NULL);
    if (!slot->out_thread) {
        slot->out.eof = 1;
    }
    if (!pty) {
        slot->err_thread = CreateThread(NULL, 0, ae_proc_win_reader, &slot->err, 0, NULL);
        if (!slot->err_thread) slot->err.eof = 1;
    }
    free(wide);
    return (int64_t)(index + 1);
cleanup:
    if (attribute_list) {
        if (attribute_list_ready) DeleteProcThreadAttributeList(attribute_list);
        free(attribute_list);
    }
    if (in_read) CloseHandle(in_read);
    if (in_write) CloseHandle(in_write);
    if (out_read) CloseHandle(out_read);
    if (out_write) CloseHandle(out_write);
    if (err_read) CloseHandle(err_read);
    if (err_write) CloseHandle(err_write);
    if (pseudo_console) ClosePseudoConsole(pseudo_console);
    if (job) CloseHandle(job);
    if (created && process.hProcess) CloseHandle(process.hProcess);
    free(wide);
    ae_fail_at(created ? "proc_spawn: cannot resume the process" : "proc_spawn: cannot start the process", line, column);
    return 0;
}
#endif

static inline int64_t ae_proc_spawn(ae_str command, size_t line, size_t column) {
#ifndef _WIN32
    int index = -1;
    for (int i = 0; i < AE_PROC_MAX_SLOTS; i++) {
        if (!ae_proc_slots[i].used) { index = i; break; }
    }
    if (index < 0) ae_fail_at("proc_spawn: too many running processes", line, column);
    int in_pipe[2] = { -1, -1 };
    int out_pipe[2] = { -1, -1 };
    int err_pipe[2] = { -1, -1 };
    int sync_pipe[2] = { -1, -1 };
    if (pipe(in_pipe) != 0 || pipe(out_pipe) != 0 || pipe(err_pipe) != 0 || pipe(sync_pipe) != 0) {
        if (in_pipe[0] >= 0) close(in_pipe[0]);
        if (in_pipe[1] >= 0) close(in_pipe[1]);
        if (out_pipe[0] >= 0) close(out_pipe[0]);
        if (out_pipe[1] >= 0) close(out_pipe[1]);
        if (err_pipe[0] >= 0) close(err_pipe[0]);
        if (err_pipe[1] >= 0) close(err_pipe[1]);
        if (sync_pipe[0] >= 0) close(sync_pipe[0]);
        if (sync_pipe[1] >= 0) close(sync_pipe[1]);
        ae_fail_at("proc_spawn: cannot create pipes", line, column);
    }
    const pid_t pid = fork();
    if (pid < 0) {
        close(in_pipe[0]); close(in_pipe[1]);
        close(out_pipe[0]); close(out_pipe[1]);
        close(err_pipe[0]); close(err_pipe[1]);
        close(sync_pipe[0]); close(sync_pipe[1]);
        ae_fail_at("proc_spawn: fork failed", line, column);
    }
    if (pid == 0) {
        close(sync_pipe[0]);
        (void)setpgid(0, 0);
        (void)dup2(in_pipe[0], 0);
        (void)dup2(out_pipe[1], 1);
        (void)dup2(err_pipe[1], 2);
        close(in_pipe[0]); close(in_pipe[1]);
        close(out_pipe[0]); close(out_pipe[1]);
        close(err_pipe[0]); close(err_pipe[1]);
        (void)signal(SIGPIPE, SIG_DFL);
        const char ready = 1;
        while (write(sync_pipe[1], &ready, 1) < 0 && errno == EINTR) {}
        close(sync_pipe[1]);
        execl("/bin/sh", "sh", "-c", command.ptr, (char *)NULL);
        _exit(127);
    }
    close(sync_pipe[1]);
    (void)setpgid(pid, pid);
    (void)signal(SIGPIPE, SIG_IGN);
    char ready = 0;
    ssize_t synchronized = 0;
    do {
        synchronized = read(sync_pipe[0], &ready, 1);
    } while (synchronized < 0 && errno == EINTR);
    (void)synchronized;
    close(sync_pipe[0]);
    close(in_pipe[0]);
    close(out_pipe[1]);
    close(err_pipe[1]);
    ae_proc_slot *slot = &ae_proc_slots[index];
    memset(slot, 0, sizeof *slot);
    slot->used = 1;
    slot->pid = pid;
    slot->stdin_fd = in_pipe[1];
    slot->status = -1;
    slot->out.fd = out_pipe[0];
    slot->err.fd = err_pipe[0];
    if (mtx_init(&slot->out.lock, mtx_plain) != thrd_success || cnd_init(&slot->out.cond) != thrd_success
        || mtx_init(&slot->err.lock, mtx_plain) != thrd_success || cnd_init(&slot->err.cond) != thrd_success) {
        close(slot->stdin_fd);
        close(slot->out.fd);
        close(slot->err.fd);
        (void)kill(-pid, SIGKILL);
        memset(slot, 0, sizeof *slot);
        ae_fail_at("proc_spawn: cannot initialize the reader locks", line, column);
    }
    slot->out_thread_valid = thrd_create(&slot->out_thread, ae_proc_reader, &slot->out) == thrd_success;
    if (!slot->out_thread_valid) {
        close(slot->out.fd);
        slot->out.fd = -1;
        slot->out.eof = 1;
    }
    slot->err_thread_valid = thrd_create(&slot->err_thread, ae_proc_reader, &slot->err) == thrd_success;
    if (!slot->err_thread_valid) {
        close(slot->err.fd);
        slot->err.fd = -1;
        slot->err.eof = 1;
    }
    return (int64_t)(index + 1);
#else
    return ae_proc_win_spawn(command, 0, line, column);
#endif
}

static inline int64_t ae_proc_spawn_pty(ae_str command, size_t line, size_t column) {
#ifndef _WIN32
    int index = -1;
    for (int i = 0; i < AE_PROC_MAX_SLOTS; i++) {
        if (!ae_proc_slots[i].used) { index = i; break; }
    }
    if (index < 0) ae_fail_at("proc_spawn_pty: too many running processes", line, column);
    const int master = posix_openpt(O_RDWR | O_NOCTTY);
    if (master < 0) ae_fail_at("proc_spawn_pty: cannot open a pty", line, column);
    if (grantpt(master) != 0 || unlockpt(master) != 0) {
        close(master);
        ae_fail_at("proc_spawn_pty: cannot grant the pty", line, column);
    }
    const char *slave_name = ptsname(master);
    if (!slave_name) {
        close(master);
        ae_fail_at("proc_spawn_pty: no slave name", line, column);
    }
    struct winsize size;
    size.ws_row = 24;
    size.ws_col = 80;
    size.ws_xpixel = 0;
    size.ws_ypixel = 0;
    (void)ioctl(master, TIOCSWINSZ, &size);
    int sync_pipe[2];
    if (pipe(sync_pipe) != 0) {
        close(master);
        ae_fail_at("proc_spawn_pty: cannot create the startup pipe", line, column);
    }
    const pid_t pid = fork();
    if (pid < 0) {
        close(sync_pipe[0]);
        close(sync_pipe[1]);
        close(master);
        ae_fail_at("proc_spawn_pty: fork failed", line, column);
    }
    if (pid == 0) {
        close(sync_pipe[0]);
        (void)setsid();
        const int slave = open(slave_name, O_RDWR);
        if (slave < 0) _exit(127);
        (void)ioctl(slave, TIOCSCTTY, 0);
        (void)dup2(slave, 0);
        (void)dup2(slave, 1);
        (void)dup2(slave, 2);
        if (slave > 2) close(slave);
        close(master);
        (void)setpgid(0, 0);
        (void)signal(SIGPIPE, SIG_DFL);
        const char ready = 1;
        while (write(sync_pipe[1], &ready, 1) < 0 && errno == EINTR) {}
        close(sync_pipe[1]);
        execl("/bin/sh", "sh", "-c", command.ptr, (char *)NULL);
        _exit(127);
    }
    close(sync_pipe[1]);
    (void)setpgid(pid, pid);
    (void)signal(SIGPIPE, SIG_IGN);
    char ready = 0;
    ssize_t synchronized = 0;
    do {
        synchronized = read(sync_pipe[0], &ready, 1);
    } while (synchronized < 0 && errno == EINTR);
    (void)synchronized;
    close(sync_pipe[0]);
    ae_proc_slot *slot = &ae_proc_slots[index];
    memset(slot, 0, sizeof *slot);
    slot->used = 1;
    slot->pid = pid;
    slot->pty = 1;
    slot->stdin_fd = -1;
    slot->status = -1;
    slot->out.fd = master;
    slot->err.fd = -1;
    slot->err.eof = 1;
    if (mtx_init(&slot->out.lock, mtx_plain) != thrd_success || cnd_init(&slot->out.cond) != thrd_success
        || mtx_init(&slot->err.lock, mtx_plain) != thrd_success || cnd_init(&slot->err.cond) != thrd_success) {
        close(master);
        (void)kill(-pid, SIGKILL);
        memset(slot, 0, sizeof *slot);
        ae_fail_at("proc_spawn_pty: cannot initialize the reader locks", line, column);
    }
    slot->out_thread_valid = thrd_create(&slot->out_thread, ae_proc_reader, &slot->out) == thrd_success;
    if (!slot->out_thread_valid) {
        close(slot->out.fd);
        slot->out.fd = -1;
        slot->out.eof = 1;
    }
    return (int64_t)(index + 1);
#else
    return ae_proc_win_spawn(command, 1, line, column);
#endif
}

static inline int64_t ae_proc_pty_resize(int64_t handle, int64_t rows, int64_t cols, size_t line, size_t column) {
#ifndef _WIN32
    const int index = ae_proc_slot_of(handle);
    if (index < 0) ae_fail_at("proc_pty_resize on a closed handle", line, column);
    ae_proc_slot *slot = &ae_proc_slots[index];
    if (!slot->pty) ae_fail_at("proc_pty_resize on a pipe session", line, column);
    if (rows <= 0 || cols <= 0) ae_fail_at("proc_pty_resize expects positive rows and columns", line, column);
    struct winsize size;
    size.ws_row = (unsigned short)rows;
    size.ws_col = (unsigned short)cols;
    size.ws_xpixel = 0;
    size.ws_ypixel = 0;
    return ioctl(slot->out.fd, TIOCSWINSZ, &size) == 0 ? 1 : 0;
#else
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0) ae_fail_at("proc_pty_resize on a closed handle", line, column);
    ae_proc_win_slot *slot = &ae_proc_win_slots[index];
    if (!slot->pty || !slot->pseudo_console) ae_fail_at("proc_pty_resize on a pipe session", line, column);
    if (rows <= 0 || cols <= 0) ae_fail_at("proc_pty_resize expects positive rows and columns", line, column);
    ae_proc_win_coord size;
    size.x = (short)cols;
    size.y = (short)rows;
    return ResizePseudoConsole(slot->pseudo_console, size) == 0 ? 1 : 0;
#endif
}

static inline ae_str ae_proc_read(int64_t handle, int64_t which, int64_t limit, size_t line, size_t column) {
#ifndef _WIN32
    const int index = ae_proc_slot_of(handle);
    if (index < 0) ae_fail_at("proc_read on a closed handle", line, column);
    if (limit < 0) limit = 0;
    if (limit == 0) return ae_str_from_parts("", 0, false);
    ae_proc_stream *stream = which == 2 ? &ae_proc_slots[index].err : &ae_proc_slots[index].out;
    mtx_lock(&stream->lock);
    while (stream->pos == stream->len && !stream->eof) {
        cnd_wait(&stream->cond, &stream->lock);
    }
    size_t take = stream->len - stream->pos;
    if (take > (size_t)limit) take = (size_t)limit;
    char *out = (char *)ae_alloc_try(take + 1u);
    if (!out) {
        mtx_unlock(&stream->lock);
        ae_trap("out of memory");
    }
    if (take > 0) memcpy(out, stream->data + stream->pos, take);
    out[take] = 0;
    stream->pos += take;
    if (stream->pos == stream->len) {
        stream->len = 0;
        stream->pos = 0;
    }
    cnd_broadcast(&stream->cond);
    mtx_unlock(&stream->lock);
    return ae_str_from_parts(out, (int64_t)take, true);
#else
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0) ae_fail_at("proc_read on a closed handle", line, column);
    if (limit < 0) limit = 0;
    if (limit == 0) return ae_str_from_parts("", 0, false);
    ae_proc_win_stream *stream = which == 2 ? &ae_proc_win_slots[index].err : &ae_proc_win_slots[index].out;
    AE_PROC_WIN_LOCK(stream);
    while (stream->pos == stream->len && !stream->eof) {
        (void)AE_PROC_WIN_WAIT(stream, 0xFFFFFFFFu);
    }
    size_t take = stream->len - stream->pos;
    if (take > (size_t)limit) take = (size_t)limit;
    char *out = (char *)ae_alloc_try(take + 1u);
    if (!out) {
        AE_PROC_WIN_UNLOCK(stream);
        ae_trap("out of memory");
    }
    if (take > 0) memcpy(out, stream->data + stream->pos, take);
    out[take] = 0;
    stream->pos += take;
    if (stream->pos == stream->len) {
        stream->len = 0;
        stream->pos = 0;
    }
    AE_PROC_WIN_WAKE_ALL(stream);
    AE_PROC_WIN_UNLOCK(stream);
    return ae_str_from_parts(out, (int64_t)take, true);
#endif
}

static int64_t ae_proc_wait_read_ffi(int64_t handle, int64_t which, int64_t timeout_ms) {
#ifndef _WIN32
    const int index = ae_proc_slot_of(handle);
    if (index < 0 || (which != 1 && which != 2)) return -1;
    ae_proc_stream *stream = which == 2 ? &ae_proc_slots[index].err : &ae_proc_slots[index].out;
    struct timespec deadline;
    if (timeout_ms >= 0) {
        (void)timespec_get(&deadline, TIME_UTC);
        const int64_t seconds = timeout_ms / 1000;
        const int64_t nanos = (timeout_ms % 1000) * 1000000;
        deadline.tv_sec += (time_t)seconds;
        deadline.tv_nsec += (long)nanos;
        if (deadline.tv_nsec >= 1000000000L) {
            deadline.tv_sec += 1;
            deadline.tv_nsec -= 1000000000L;
        }
    }
    int ready = 1;
    mtx_lock(&stream->lock);
    while (stream->pos == stream->len && !stream->eof) {
        if (timeout_ms == 0) {
            ready = 0;
            break;
        }
        const int status = timeout_ms < 0
            ? cnd_wait(&stream->cond, &stream->lock)
            : cnd_timedwait(&stream->cond, &stream->lock, &deadline);
        if (status == thrd_timedout) {
            ready = 0;
            break;
        }
        if (status != thrd_success) {
            ready = -1;
            break;
        }
    }
    mtx_unlock(&stream->lock);
    return ready;
#else
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0 || (which != 1 && which != 2)) return -1;
    ae_proc_win_stream *stream = which == 2 ? &ae_proc_win_slots[index].err : &ae_proc_win_slots[index].out;
    extern unsigned long long GetTickCount64(void);
    const unsigned long long started = GetTickCount64();
    AE_PROC_WIN_LOCK(stream);
    while (stream->pos == stream->len && !stream->eof) {
        unsigned long wait_ms = 0xFFFFFFFFu;
        if (timeout_ms == 0) {
            AE_PROC_WIN_UNLOCK(stream);
            return 0;
        }
        if (timeout_ms > 0) {
            const unsigned long long elapsed = GetTickCount64() - started;
            if (elapsed >= (unsigned long long)timeout_ms) {
                AE_PROC_WIN_UNLOCK(stream);
                return 0;
            }
            wait_ms = (unsigned long)((unsigned long long)timeout_ms - elapsed);
        }
        if (!AE_PROC_WIN_WAIT(stream, wait_ms)) {
            AE_PROC_WIN_UNLOCK(stream);
            return 0;
        }
    }
    AE_PROC_WIN_UNLOCK(stream);
    return 1;
#endif
}

static inline int64_t ae_proc_write(int64_t handle, ae_str data, size_t line, size_t column) {
#ifndef _WIN32
    const int index = ae_proc_slot_of(handle);
    if (index < 0) ae_fail_at("proc_write on a closed handle", line, column);
    ae_proc_slot *slot = &ae_proc_slots[index];
    const int target = slot->pty ? slot->out.fd : slot->stdin_fd;
    if (target < 0) ae_fail_at("proc_write: the child's stdin is closed", line, column);
    size_t written = 0;
    while (written < (size_t)data.len) {
        const ssize_t step = write(target, data.ptr + written, (size_t)data.len - written);
        if (step <= 0) ae_fail_at("proc_write: the child's stdin is closed", line, column);
        written += (size_t)step;
    }
    return (int64_t)written;
#else
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0) ae_fail_at("proc_write on a closed handle", line, column);
    ae_proc_win_slot *slot = &ae_proc_win_slots[index];
    if (!slot->stdin_fd) ae_fail_at("proc_write: the child's stdin is closed", line, column);
    size_t written = 0;
    while (written < (size_t)data.len) {
        const size_t remaining = (size_t)data.len - written;
        const unsigned long request = remaining > 0x40000000u ? 0x40000000u : (unsigned long)remaining;
        unsigned long step = 0;
        if (!WriteFile(slot->stdin_fd, data.ptr + written, request, &step, NULL) || step == 0) {
            ae_fail_at("proc_write: the child's stdin is closed", line, column);
        }
        written += (size_t)step;
    }
    return (int64_t)written;
#endif
}

static inline int64_t ae_proc_wait(int64_t handle, size_t line, size_t column) {
#ifndef _WIN32
    const int index = ae_proc_slot_of(handle);
    if (index < 0) ae_fail_at("proc_wait on a closed handle", line, column);
    ae_proc_slot *slot = &ae_proc_slots[index];
    if (!slot->waited) {
        int status = 0;
        while (waitpid(slot->pid, &status, 0) < 0) {
            if (errno != EINTR) ae_fail_at("proc_wait: waitpid failed", line, column);
        }
        (void)kill(-slot->pid, SIGKILL);
        slot->waited = 1;
        slot->status = WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
        if (slot->stdin_fd >= 0) {
            close(slot->stdin_fd);
            slot->stdin_fd = -1;
        }
    }
    return slot->status;
#else
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0) ae_fail_at("proc_wait on a closed handle", line, column);
    ae_proc_win_slot *slot = &ae_proc_win_slots[index];
    if (!slot->waited) {
        if (WaitForSingleObject(slot->process, 0xFFFFFFFFu) != 0) ae_fail_at("proc_wait: waiting failed", line, column);
        unsigned long status = 0;
        if (!GetExitCodeProcess(slot->process, &status)) ae_fail_at("proc_wait: exit status failed", line, column);
        slot->waited = 1;
        slot->status = (int)status;
    }
    if (slot->job) (void)TerminateJobObject(slot->job, 1);
    if (slot->stdin_fd) {
        CloseHandle(slot->stdin_fd);
        slot->stdin_fd = NULL;
    }
    return slot->status;
#endif
}

static inline int64_t ae_proc_kill(int64_t handle, size_t line, size_t column) {
#ifndef _WIN32
    (void)line;
    (void)column;
    const int index = ae_proc_slot_of(handle);
    if (index < 0) return 0;
    ae_proc_slot *slot = &ae_proc_slots[index];
    if (!slot->waited) {
        (void)kill(-slot->pid, SIGKILL);
        int status = 0;
        while (waitpid(slot->pid, &status, 0) < 0) {
            if (errno != EINTR) break;
        }
        slot->waited = 1;
        slot->status = WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
    }
    (void)kill(-slot->pid, SIGKILL);
    if (slot->stdin_fd >= 0) {
        close(slot->stdin_fd);
        slot->stdin_fd = -1;
    }
    return slot->status;
#else
    (void)line;
    (void)column;
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0) return 0;
    ae_proc_win_slot *slot = &ae_proc_win_slots[index];
    if (!slot->waited) {
        if (slot->job) (void)TerminateJobObject(slot->job, 1);
        else (void)TerminateProcess(slot->process, 1);
        (void)WaitForSingleObject(slot->process, 0xFFFFFFFFu);
        unsigned long status = 0;
        (void)GetExitCodeProcess(slot->process, &status);
        slot->status = (int)status;
        slot->waited = 1;
    }
    if (slot->job) (void)TerminateJobObject(slot->job, 1);
    if (slot->stdin_fd) {
        CloseHandle(slot->stdin_fd);
        slot->stdin_fd = NULL;
    }
    return slot->status;
#endif
}

static inline int64_t ae_proc_close(int64_t handle, size_t line, size_t column) {
#ifndef _WIN32
    (void)line;
    (void)column;
    const int index = ae_proc_slot_of(handle);
    if (index < 0) return 0;
    ae_proc_slot *slot = &ae_proc_slots[index];
    if (!slot->waited) {
        (void)kill(-slot->pid, SIGKILL);
        int status = 0;
        while (waitpid(slot->pid, &status, 0) < 0) {
            if (errno != EINTR) break;
        }
    }
    (void)kill(-slot->pid, SIGKILL);
    ae_proc_release_slot(slot);
    return 0;
#else
    (void)line;
    (void)column;
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0) return 0;
    ae_proc_win_slot *slot = &ae_proc_win_slots[index];
    if (!slot->waited) {
        if (slot->job) (void)TerminateJobObject(slot->job, 1);
        else (void)TerminateProcess(slot->process, 1);
        (void)WaitForSingleObject(slot->process, 0xFFFFFFFFu);
        unsigned long status = 0;
        (void)GetExitCodeProcess(slot->process, &status);
        slot->status = (int)status;
        slot->waited = 1;
    } else if (slot->job) {
        (void)TerminateJobObject(slot->job, 1);
    }
    ae_proc_win_release(slot);
    return 0;
#endif
}

// Advisory whole-file locks. Each lock opens its own descriptor (or handle),
// so two locks conflict even inside one process. A handle is a slot number
// plus one; zero means the lock was unavailable (a non-blocking conflict) or
// the file could not be opened.
#ifndef _WIN32
#include <unistd.h>
#include <fcntl.h>
#include <sys/file.h>
#else
// The pure runtime does not include <windows.h>: the handful of Win32 entry
// points it uses are declared here, with the OVERLAPPED layout LockFileEx
// takes on the 64-bit targets this compiler emits.
typedef struct ae_lock_overlapped {
    void *internal;
    void *internal_high;
    unsigned long offset;
    unsigned long offset_high;
    void *event;
} ae_lock_overlapped;
extern void *CreateFileW(const wchar_t *path, unsigned long access, unsigned long share, void *security, unsigned long disposition, unsigned long flags, void *template_file);
extern int LockFileEx(void *handle, unsigned long flags, unsigned long reserved, unsigned long low, unsigned long high, ae_lock_overlapped *overlapped);
extern int UnlockFileEx(void *handle, unsigned long reserved, unsigned long low, unsigned long high, ae_lock_overlapped *overlapped);
extern int CloseHandle(void *handle);
#endif

typedef struct ae_lock_slot {
    int used;
    uint64_t generation;
    int64_t fd;
} ae_lock_slot;

#define AE_LOCK_MAX_SLOTS 32
#if defined(__GNUC__) || defined(__clang__)
#define AE_LOCK_UNUSED __attribute__((unused))
#else
#define AE_LOCK_UNUSED
#endif
static ae_lock_slot ae_lock_slots[AE_LOCK_MAX_SLOTS] AE_LOCK_UNUSED;
static atomic_flag ae_lock_table_flag AE_LOCK_UNUSED = ATOMIC_FLAG_INIT;

static inline void ae_lock_table_acquire(void) {
    while (atomic_flag_test_and_set_explicit(&ae_lock_table_flag, memory_order_acquire)) {}
}

static inline void ae_lock_table_release(void) {
    atomic_flag_clear_explicit(&ae_lock_table_flag, memory_order_release);
}

static inline int ae_lock_reserve(uint64_t *generation) {
    ae_lock_table_acquire();
    int found = -1;
    for (int i = 0; i < AE_LOCK_MAX_SLOTS; i++) {
        if (ae_lock_slots[i].used == 0) {
            found = i;
            ae_lock_slots[i].used = 2;
            ae_lock_slots[i].generation += 1u;
            ae_lock_slots[i].fd = 0;
            *generation = ae_lock_slots[i].generation;
            break;
        }
    }
    ae_lock_table_release();
    return found;
}

static inline void ae_lock_abort_reservation(int index) {
    ae_lock_table_acquire();
    ae_lock_slots[index].used = 0;
    ae_lock_slots[index].fd = 0;
    ae_lock_table_release();
}

static inline int64_t ae_lock_commit(int index, uint64_t generation, int64_t fd) {
    ae_lock_table_acquire();
    ae_lock_slots[index].used = 1;
    ae_lock_slots[index].fd = fd;
    ae_lock_table_release();
    return (int64_t)((generation << 16) | (uint64_t)(index + 1));
}

static inline int64_t ae_lock_file(ae_str path, int64_t exclusive, int64_t wait, size_t line, size_t column) {
    (void)line;
    (void)column;
    uint64_t generation = 0;
    const int index = ae_lock_reserve(&generation);
    if (index < 0) return -3;
#ifndef _WIN32
    char *narrow = (char *)ae_alloc_try((size_t)path.len + 1u);
    if (!narrow) {
        ae_lock_abort_reservation(index);
        return -1;
    }
    memcpy(narrow, path.ptr, (size_t)path.len);
    narrow[path.len] = 0;
    const int fd = exclusive != 0
        ? open(narrow, O_RDWR | O_CREAT, 0666)
        : open(narrow, O_RDONLY);
    free(narrow);
    if (fd < 0) {
        ae_lock_abort_reservation(index);
        return -1;
    }
    int operation = exclusive != 0 ? LOCK_EX : LOCK_SH;
    if (wait == 0) operation |= LOCK_NB;
    int locked = -1;
    do {
        locked = flock(fd, operation);
    } while (locked != 0 && errno == EINTR);
    if (locked != 0) {
        const int failure = errno;
        close(fd);
        ae_lock_abort_reservation(index);
        return wait == 0 && (failure == EWOULDBLOCK || failure == EAGAIN) ? -2 : -1;
    }
    return ae_lock_commit(index, generation, fd);
#else
    extern unsigned long GetLastError(void);
    wchar_t *wide = ae_path_wide(path);
    if (!wide) {
        ae_lock_abort_reservation(index);
        return -1;
    }
    const unsigned long access = exclusive != 0 ? 0xC0000000ul : 0x80000000ul;
    const unsigned long disposition = exclusive != 0 ? 4ul : 3ul;
    void *handle = CreateFileW(wide, access, 0x3ul, NULL, disposition, 0ul, NULL);
    free(wide);
    if (handle == (void *)-1) {
        ae_lock_abort_reservation(index);
        return -1;
    }
    ae_lock_overlapped overlapped;
    memset(&overlapped, 0, sizeof overlapped);
    unsigned long flags = 0;
    if (exclusive != 0) flags |= 0x2ul; // LOCKFILE_EXCLUSIVE_LOCK
    if (wait == 0) flags |= 0x1ul;      // LOCKFILE_FAIL_IMMEDIATELY
    if (!LockFileEx(handle, flags, 0, 0xFFFFFFFFul, 0xFFFFFFFFul, &overlapped)) {
        const unsigned long failure = GetLastError();
        CloseHandle(handle);
        ae_lock_abort_reservation(index);
        return wait == 0 && failure == 33ul ? -2 : -1;
    }
    return ae_lock_commit(index, generation, (int64_t)(intptr_t)handle);
#endif
}

static inline int64_t ae_unlock_file(int64_t handle, size_t line, size_t column) {
    (void)line;
    (void)column;
    if (handle <= 0) return 0;
    const uint64_t raw = (uint64_t)handle;
    const int index = (int)(raw & 0xFFFFu) - 1;
    if (index < 0 || index >= AE_LOCK_MAX_SLOTS) return 0;
    const uint64_t generation = raw >> 16;
    ae_lock_table_acquire();
    ae_lock_slot *slot = &ae_lock_slots[index];
    if (slot->used != 1 || slot->generation != generation) {
        ae_lock_table_release();
        return 0;
    }
    slot->used = 2;
    const int64_t fd = slot->fd;
    slot->fd = 0;
    ae_lock_table_release();
#ifndef _WIN32
    (void)flock((int)fd, LOCK_UN);
    close((int)fd);
#else
    void *handle_ptr = (void *)(intptr_t)fd;
    ae_lock_overlapped overlapped;
    memset(&overlapped, 0, sizeof overlapped);
    (void)UnlockFileEx(handle_ptr, 0, 0xFFFFFFFFul, 0xFFFFFFFFul, &overlapped);
    CloseHandle(handle_ptr);
#endif
    ae_lock_table_acquire();
    slot->used = 0;
    slot->fd = 0;
    ae_lock_table_release();
    return 1;
}

static inline int64_t ae_net_udp_bind(int64_t port, size_t line, size_t column) {
    if (port < 0 || port > 65535) ae_fail_at("udp_bind expects a port in 0..65535", line, column);
    const ae_net_tcp_socket fd = ae_net_tcp_os_socket_kind(2, line, column);
    if (fd == AE_NET_TCP_BAD) ae_net_tcp_fail("udp_bind", ae_net_tcp_last_error(), line, column);
    if (ae_net_tcp_os_reuse(fd) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("udp_bind", ae_net_tcp_last_error(), line, column); }
    if (ae_net_tcp_os_bind(fd, 0x7f000001u, (uint16_t)port) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("udp_bind bind", ae_net_tcp_last_error(), line, column); }
    return (int64_t)fd;
}
static inline int64_t ae_net_udp_port(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("udp_port on a closed handle", line, column);
    const uint16_t port = ae_net_tcp_os_port((ae_net_tcp_socket)(intptr_t)handle);
    if (port == 0) ae_net_tcp_fail("udp_port", ae_net_tcp_last_error(), line, column);
    return (int64_t)port;
}
static inline int64_t ae_net_udp_send_to(int64_t handle, ae_str host, int64_t port, ae_str data, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("udp_send_to on a closed handle", line, column);
    if (port < 1 || port > 65535) ae_fail_at("udp_send_to expects a port in 1..65535", line, column);
    if (data.len < 0 || data.len > 65507) ae_fail_at("udp_send_to payload limit is 65507 bytes", line, column);
    const uint32_t addr = ae_net_tcp_resolve_host(host, line, column);
    const int64_t sent = ae_net_tcp_os_sendto((ae_net_tcp_socket)(intptr_t)handle, addr, (uint16_t)port, data.ptr, data.len);
    if (sent < 0) ae_net_tcp_fail("udp_send_to", ae_net_tcp_last_error(), line, column);
    return sent;
}
static inline ae_read_result ae_net_udp_recv_timeout(int64_t handle, int64_t limit, int64_t ms, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("udp_recv_timeout on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail_at("udp_recv_timeout expects a limit in 1..1048576", line, column);
    if (ms < 1 || ms > 3600000) ae_fail_at("udp_recv_timeout expects a deadline in 1..3600000 ms", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    ae_net_tcp_os_timeout(fd, ms);
    char *buffer = (char *)malloc((size_t)limit + 1);
    if (!buffer) ae_trap("out of memory");
    const int64_t got = ae_net_tcp_os_recvfrom(fd, buffer, limit);
    const long code = got < 0 ? ae_net_tcp_last_error() : 0;
    ae_net_tcp_os_timeout(fd, 0);
    ae_read_result out;
    out.status = 1;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
    if (got < 0) {
        free(buffer);
        if (ae_net_tcp_os_timed_out(code)) {
            out.error = ae_str_from_parts("timed out", 9, false);
            return out;
        }
        ae_net_tcp_fail("udp_recv_timeout", code, line, column);
    }
    buffer[got] = 0;
    out.status = 0;
    out.text = ae_str_from_parts(buffer, got, true);
    return out;
}
static inline ae_str ae_net_udp_recv_from(int64_t handle, int64_t limit, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("udp_recv_from on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail_at("udp_recv_from expects a limit in 1..1048576", line, column);
    char *buffer = (char *)malloc((size_t)limit + 1);
    if (!buffer) ae_trap("out of memory");
    const int64_t got = ae_net_tcp_os_recvfrom((ae_net_tcp_socket)(intptr_t)handle, buffer, limit);
    if (got < 0) { free(buffer); ae_net_tcp_fail("udp_recv_from", ae_net_tcp_last_error(), line, column); }
    buffer[got] = 0;
    return ae_str_from_parts(buffer, got, true);
}
// Wrapping/saturating/checked integer helpers (the `wrapping_*`,
// `saturating_*` and `checked_*` methods). GCC and Clang both provide the
// overflow builtins, so the helper family is one macro set instantiated per
// width below; matching the checked semantics of the main runtime.
#define AE_WRAP_BIN_S(T, U, OP, a, b) do { U u = (U)((U)(a) OP (U)(b)); T r; memcpy(&r, &u, sizeof(r)); return r; } while (0)
#define AE_WRAP_NEG_S(T, U, a) do { U u = (U)(0 - (U)(a)); T r; memcpy(&r, &u, sizeof(r)); return r; } while (0)
#define AE_SAT_ADD_S(T, MIN, MAX, a, b) do { T r; if (__builtin_add_overflow((a), (b), &r)) return (b) > 0 ? (MAX) : (MIN); return r; } while (0)
#define AE_SAT_SUB_S(T, MIN, MAX, a, b) do { T r; if (__builtin_sub_overflow((a), (b), &r)) return (b) < 0 ? (MAX) : (MIN); return r; } while (0)
#define AE_SAT_MUL_S(T, MIN, MAX, a, b) do { T r; if (__builtin_mul_overflow((a), (b), &r)) return (((a) > 0) == ((b) > 0)) ? (MAX) : (MIN); return r; } while (0)
#define AE_SAT_ADD_U(T, MAX, a, b) do { T r; if (__builtin_add_overflow((a), (b), &r)) return (MAX); return r; } while (0)
#define AE_SAT_SUB_U(T, MAX, a, b) do { T r; if (__builtin_sub_overflow((a), (b), &r)) return 0; return r; } while (0)
#define AE_SAT_MUL_U(T, MAX, a, b) do { T r; if (__builtin_mul_overflow((a), (b), &r)) return (MAX); return r; } while (0)
#define AE_OPT_ADD_S(T, MIN, MAX, a, b, out) return !__builtin_add_overflow((a), (b), (out))
#define AE_OPT_SUB_S(T, MIN, MAX, a, b, out) return !__builtin_sub_overflow((a), (b), (out))
#define AE_OPT_MUL_S(T, MIN, MAX, a, b, out) return !__builtin_mul_overflow((a), (b), (out))
#define AE_OPT_ADD_U(T, MAX, a, b, out) return !__builtin_add_overflow((a), (b), (out))
#define AE_OPT_SUB_U(T, MAX, a, b, out) return !__builtin_sub_overflow((a), (b), (out))
#define AE_OPT_MUL_U(T, MAX, a, b, out) return !__builtin_mul_overflow((a), (b), (out))
#define AE_OPT_DIV_S(T, MIN, a, b, out) do { if ((b) == 0 || ((a) == (MIN) && (b) == -1)) return false; *(out) = (T)((a) / (b)); return true; } while (0)
#define AE_OPT_MOD_S(T, MIN, a, b, out) do { if ((b) == 0 || ((a) == (MIN) && (b) == -1)) return false; *(out) = (T)((a) % (b)); return true; } while (0)
#define AE_OPT_NEG_S(T, MIN, a, out) do { if ((a) == (MIN)) return false; *(out) = (T)(-(a)); return true; } while (0)
#define AE_OPT_DIV_U(T, MAX, a, b, out) do { if ((b) == 0) return false; *(out) = (T)((a) / (b)); return true; } while (0)
#define AE_OPT_MOD_U(T, MAX, a, b, out) do { if ((b) == 0) return false; *(out) = (T)((a) % (b)); return true; } while (0)

// parse_int: status 0 = value, 1 = empty/sign-only, 2 = not a base-10
// integer, 3 = out of i64 range. The emitter turns the status into the
// Result enum's Ok/Err payload.
typedef struct { int64_t status; int64_t value; } ae_parse_i64_result;
static inline ae_parse_i64_result ae_parse_i64(ae_str text) {
    int64_t at = 0;
    bool negative = false;
    if (text.len > 0 && (text.ptr[0] == '-' || text.ptr[0] == '+')) {
        negative = text.ptr[0] == '-';
        at = 1;
    }
    if (at >= text.len) {
        ae_parse_i64_result bad = { 1, 0 };
        return bad;
    }
    uint64_t magnitude = 0;
    const uint64_t limit = negative ? (uint64_t)INT64_MAX + 1u : (uint64_t)INT64_MAX;
    for (; at < text.len; at++) {
        const char c = text.ptr[at];
        if (c < '0' || c > '9') {
            ae_parse_i64_result bad = { 2, 0 };
            return bad;
        }
        const uint64_t digit = (uint64_t)(c - '0');
        if (magnitude > (limit - digit) / 10u) {
            ae_parse_i64_result bad = { 3, 0 };
            return bad;
        }
        magnitude = magnitude * 10u + digit;
    }
    ae_parse_i64_result out = { 0, negative ? (int64_t)(0u - magnitude) : (int64_t)magnitude };
    return out;
}

// parse_f64: correctly-rounded decimal parse (strtod), the f64 companion to
// parse_int. The whole string must be a decimal literal; a partial read or no
// conversion traps at the call site. A short stack buffer holds the
// NUL-terminated copy strtod needs, so no allocator is touched.
static inline double ae_parse_f64(ae_str text, size_t line, size_t column) {
    char buffer[512];
    if (text.len <= 0 || (size_t)text.len >= sizeof buffer) ae_fail_at("invalid float literal", line, column);
    memcpy(buffer, text.ptr, (size_t)text.len);
    buffer[text.len] = '\0';
    char *end = NULL;
    const double value = strtod(buffer, &end);
    if (end == buffer || *end != '\0') ae_fail_at("invalid float literal", line, column);
    return value;
}

// to_i64: status 0 = value, 1 = not finite, 2 = outside the i64 range,
// 3 = not an exact integer. The emitter turns the status into IntResult's
// Ok/Err payload.
typedef struct { int64_t status; int64_t value; } ae_f64_to_i64_result;
static inline ae_f64_to_i64_result ae_f64_to_i64_checked(double value) {
    ae_f64_to_i64_result out;
    if (!isfinite(value)) {
        out.status = 1;
        out.value = 0;
        return out;
    }
    if (value < -9223372036854775808.0 || value >= 9223372036854775808.0) {
        out.status = 2;
        out.value = 0;
        return out;
    }
    const int64_t converted = (int64_t)value;
    if ((double)converted != value) {
        out.status = 3;
        out.value = 0;
        return out;
    }
    out.status = 0;
    out.value = converted;
    return out;
}

// Token cursors (the `tokenize`/`for t in cursor` form): the cursor holds a
// view of the base text and an inline copy of the separator, so a temporary
// separator is safe and iterating allocates nothing. Boundaries match
// `split`: a trailing separator yields a final empty token, and empty input
// yields one empty token.
#define AE_TOKENS_SEP_MAX 16
typedef struct {
    ae_str text;
    char sep[AE_TOKENS_SEP_MAX];
    int64_t sep_len;
    int64_t pos;
    bool done;
    ae_str current;
} ae_tokens;
static inline ae_tokens ae_tokens_new_at(ae_str text, ae_str sep, size_t line, size_t column) {
    if (sep.len <= 0) ae_fail_at("empty separator", line, column);
    if (sep.len > AE_TOKENS_SEP_MAX) ae_fail_at("token separator longer than 16 bytes", line, column);
    ae_tokens cursor;
    cursor.text = text;
    memcpy(cursor.sep, sep.ptr, (size_t)sep.len);
    cursor.sep_len = sep.len;
    cursor.pos = 0;
    cursor.done = false;
    cursor.current = ae_str_from_parts("", 0, false);
    return cursor;
}
static inline ae_tokens ae_tokens_new(ae_str text, ae_str sep) {
    return ae_tokens_new_at(text, sep, 0, 0);
}
static inline void ae_tokens_reset(ae_tokens *cursor) {
    cursor->pos = 0;
    cursor->done = false;
    cursor->current = ae_str_from_parts("", 0, false);
}
static inline bool ae_tokens_next(ae_tokens *cursor) {
    if (cursor->done) return false;
    const int64_t start = cursor->pos;
    int64_t at = -1;
    if (cursor->sep_len == 1) {
        const char *hit = (const char *)memchr(cursor->text.ptr + start, cursor->sep[0], (size_t)(cursor->text.len - start));
        if (hit) at = (int64_t)(hit - cursor->text.ptr);
    } else {
        const char first = cursor->sep[0];
        for (int64_t i = start; i + cursor->sep_len <= cursor->text.len; ) {
            const char *hit = (const char *)memchr(
                cursor->text.ptr + i,
                first,
                (size_t)(cursor->text.len - cursor->sep_len - i + 1)
            );
            if (!hit) break;
            i = (int64_t)(hit - cursor->text.ptr);
            if (memcmp(hit, cursor->sep, (size_t)cursor->sep_len) == 0) {
                at = i;
                break;
            }
            i += 1;
        }
    }
    if (at < 0) {
        cursor->current = ae_str_from_parts(cursor->text.ptr + start, cursor->text.len - start, false);
        cursor->pos = cursor->text.len;
        cursor->done = true;
    } else {
        cursor->current = ae_str_from_parts(cursor->text.ptr + start, at - start, false);
        cursor->pos = at + cursor->sep_len;
    }
    return true;
}
static inline ae_str ae_tokens_current(const ae_tokens *cursor) { return cursor->current; }

// Atomic cells (spec/concurrency.md §8): one process-lifetime C11 atomic
// behind a copy-semantics handle. Copying the struct shares the cell;
// nothing frees it; every operation is seq_cst.
typedef struct { _Atomic int64_t *cell; } ae_atomic;
static inline ae_atomic ae_cell_new(int64_t seed) {
    _Atomic int64_t *cell = (_Atomic int64_t *)malloc(sizeof(_Atomic int64_t));
    if (!cell) ae_trap("out of memory");
    atomic_store_explicit(cell, seed, memory_order_seq_cst);
    ae_atomic value = { cell };
    return value;
}
static inline int64_t ae_cell_load(ae_atomic a) {
    return atomic_load_explicit(a.cell, memory_order_seq_cst);
}
static inline void ae_cell_store(ae_atomic a, int64_t value) {
    atomic_store_explicit(a.cell, value, memory_order_seq_cst);
}
static inline int64_t ae_cell_add(ae_atomic a, int64_t value) {
    return atomic_fetch_add_explicit(a.cell, value, memory_order_seq_cst);
}
static inline bool ae_cell_cas(ae_atomic a, int64_t expected, int64_t replacement) {
    int64_t observed = expected;
    return atomic_compare_exchange_strong_explicit(
        a.cell,
        &observed,
        replacement,
        memory_order_seq_cst,
        memory_order_seq_cst
    );
}

// JSON reader (ADR-0238): a path query over a string, with the kind checks
// and distinct "missing", "wrong shape" and "syntax" errors the language
// reports as Result payloads. There is no container type to own or release.
typedef struct { ae_str f0; } ae_json_text;
typedef struct { int64_t f0; } ae_json_number;
typedef struct { bool f0; } ae_json_flag;
typedef struct { int64_t status; union { ae_json_text v0; ae_json_text v1; } u; } ae_json_read_result;
typedef struct { int64_t status; union { ae_json_number v0; ae_json_text v1; } u; } ae_json_int_result;
typedef struct { int64_t status; union { ae_json_flag v0; ae_json_text v1; } u; } ae_json_bool_result;
static inline ae_str ae_json_error(const char *text) { return ae_str_alloc_copy(text, (int64_t)strlen(text)); }

// A path query, not a document model: one call selects one value and reports it
// as text, an integer or a boolean. The document is rescanned per call, which is
// the right trade for config-sized input and keeps JSON out of the type system:
// there is no container type to own, borrow or release.
#define AE_JSON_OK 0
#define AE_JSON_SYNTAX 1
#define AE_JSON_MISSING 2
#define AE_JSON_EXPECTED 3
#define AE_JSON_DEPTH 64
#define AE_JSON_STRING 0
#define AE_JSON_NUMBER 1
#define AE_JSON_BOOL 2
#define AE_JSON_NULL 3
#define AE_JSON_ARRAY 4
#define AE_JSON_OBJECT 5

static inline void ae_json_ws(const char *t, int64_t n, int64_t *i) {
    while (*i < n) {
        const char c = t[*i];
        if (c != ' ' && c != '\t' && c != '\n' && c != '\r') break;
        *i += 1;
    }
}
static inline int ae_json_hex(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}
static inline int ae_json_utf8(char *out, unsigned cp) {
    if (cp < 0x80u) { out[0] = (char)cp; return 1; }
    if (cp < 0x800u) { out[0] = (char)(0xC0u | (cp >> 6)); out[1] = (char)(0x80u | (cp & 0x3Fu)); return 2; }
    if (cp < 0x10000u) { out[0] = (char)(0xE0u | (cp >> 12)); out[1] = (char)(0x80u | ((cp >> 6) & 0x3Fu)); out[2] = (char)(0x80u | (cp & 0x3Fu)); return 3; }
    out[0] = (char)(0xF0u | (cp >> 18)); out[1] = (char)(0x80u | ((cp >> 12) & 0x3Fu)); out[2] = (char)(0x80u | ((cp >> 6) & 0x3Fu)); out[3] = (char)(0x80u | (cp & 0x3Fu)); return 4;
}
static inline int ae_json_skip_string(const char *t, int64_t n, int64_t *i) {
    if (*i >= n || t[*i] != '"') return 0;
    int64_t j = *i + 1;
    while (j < n) {
        const unsigned char c = (unsigned char)t[j];
        if (c == '"') { *i = j + 1; return 1; }
        if (c == '\\') { j += 2; continue; }
        if (c < 0x20u) return 0;
        j += 1;
    }
    return 0;
}
static inline int ae_json_skip_value(const char *t, int64_t n, int64_t *i, int depth) {
    if (depth > AE_JSON_DEPTH) return 0;
    ae_json_ws(t, n, i);
    if (*i >= n) return 0;
    const char c = t[*i];
    if (c == '"') return ae_json_skip_string(t, n, i);
    if (c == '{' || c == '[') {
        const char close = c == '{' ? '}' : ']';
        *i += 1;
        ae_json_ws(t, n, i);
        if (*i < n && t[*i] == close) { *i += 1; return 1; }
        for (;;) {
            ae_json_ws(t, n, i);
            if (c == '{') {
                if (!ae_json_skip_string(t, n, i)) return 0;
                ae_json_ws(t, n, i);
                if (*i >= n || t[*i] != ':') return 0;
                *i += 1;
            }
            if (!ae_json_skip_value(t, n, i, depth + 1)) return 0;
            ae_json_ws(t, n, i);
            if (*i >= n) return 0;
            if (t[*i] == ',') { *i += 1; continue; }
            if (t[*i] == close) { *i += 1; return 1; }
            return 0;
        }
    }
    // A bare token: number, true, false or null. Its end is punctuation or space.
    const int64_t start = *i;
    while (*i < n) {
        const char d = t[*i];
        if (d == ',' || d == '}' || d == ']' || d == ' ' || d == '\t' || d == '\r' || d == '\n') break;
        *i += 1;
    }
    return *i > start;
}
// Decodes one JSON string at *i into an owned string, resolving escapes (and
// surrogate pairs) so the language never sees a \uXXXX sequence.
static inline int ae_json_decode(const char *t, int64_t n, int64_t *i, ae_str *out, size_t line, size_t column) {
    if (*i >= n || t[*i] != '"') return 0;
    int64_t j = *i + 1;
    while (j < n) {
        const unsigned char c = (unsigned char)t[j];
        if (c == '"') break;
        if (c == '\\') { j += 2; continue; }
        if (c < 0x20u) return 0;
        j += 1;
    }
    if (j >= n) return 0;
    const int64_t raw = j - (*i + 1);
    char *buffer = (char *)ae_std_alloc((int64_t)((size_t)raw + 1), (int64_t)line, (int64_t)column);
    int64_t s = *i + 1;
    int64_t k = 0;
    while (s < j) {
        const unsigned char c = (unsigned char)t[s];
        if (c != '\\') { buffer[k] = (char)c; k += 1; s += 1; continue; }
        s += 1;
        if (s >= j) { free(buffer); return 0; }
        const char e = t[s];
        s += 1;
        switch (e) {
            case '"': buffer[k] = '"'; k += 1; break;
            case '\\': buffer[k] = '\\'; k += 1; break;
            case '/': buffer[k] = '/'; k += 1; break;
            case 'b': buffer[k] = '\b'; k += 1; break;
            case 'f': buffer[k] = '\f'; k += 1; break;
            case 'n': buffer[k] = '\n'; k += 1; break;
            case 'r': buffer[k] = '\r'; k += 1; break;
            case 't': buffer[k] = '\t'; k += 1; break;
            case 'u': {
                unsigned cp = 0;
                if (s + 4 > j) { free(buffer); return 0; }
                for (int d = 0; d < 4; d++) {
                    const int v = ae_json_hex(t[s + d]);
                    if (v < 0) { free(buffer); return 0; }
                    cp = (cp << 4) | (unsigned)v;
                }
                s += 4;
                if (cp >= 0xD800u && cp <= 0xDBFFu && s + 6 <= j && t[s] == '\\' && t[s + 1] == 'u') {
                    unsigned low = 0;
                    int ok = 1;
                    for (int d = 0; d < 4; d++) {
                        const int v = ae_json_hex(t[s + 2 + d]);
                        if (v < 0) { ok = 0; break; }
                        low = (low << 4) | (unsigned)v;
                    }
                    if (ok && low >= 0xDC00u && low <= 0xDFFFu) {
                        cp = 0x10000u + ((cp - 0xD800u) << 10) + (low - 0xDC00u);
                        s += 6;
                    }
                }
                // A NUL would end the string early for every C consumer.
                if (cp == 0) { free(buffer); return 0; }
                k += ae_json_utf8(buffer + k, cp);
                break;
            }
            default: free(buffer); return 0;
        }
    }
    buffer[k] = 0;
    out->ptr = buffer;
    out->len = k;
    out->owned = true;
    *i = j + 1;
    return 1;
}
static inline int ae_json_kind(const char *t, int64_t n, int64_t start) {
    if (start >= n) return -1;
    const char c = t[start];
    if (c == '"') return AE_JSON_STRING;
    if (c == '{') return AE_JSON_OBJECT;
    if (c == '[') return AE_JSON_ARRAY;
    if (c == 't' || c == 'f') return AE_JSON_BOOL;
    if (c == 'n') return AE_JSON_NULL;
    return AE_JSON_NUMBER;
}
static const char *ae_json_kind_name(int kind) {
    switch (kind) {
        case AE_JSON_STRING: return "a string";
        case AE_JSON_NUMBER: return "a number";
        case AE_JSON_BOOL: return "a boolean";
        case AE_JSON_NULL: return "null";
        case AE_JSON_ARRAY: return "an array";
        case AE_JSON_OBJECT: return "an object";
        default: return "nothing";
    }
}
// Locates one member inside the object at *pos, leaving its value span in
// *vs/*ve. *found separates "no such member" from "not an object at all".
static inline int ae_json_member(const char *t, int64_t n, int64_t *pos, const char *key, int64_t key_len, int64_t *vs, int64_t *ve, int *found, size_t line, size_t column) {
    *found = 0;
    int64_t i = *pos;
    if (i >= n || t[i] != '{') return 0;
    i += 1;
    ae_json_ws(t, n, &i);
    if (i < n && t[i] == '}') { *pos = i + 1; return 1; }
    for (;;) {
        ae_json_ws(t, n, &i);
        if (i >= n || t[i] != '"') return 0;
        // Fast path: unescaped keys can be matched directly without heap allocation.
        int64_t j = i + 1;
        int has_escape = 0;
        while (j < n) {
            const unsigned char ch = (unsigned char)t[j];
            if (ch == '"') break;
            if (ch == '\\') { has_escape = 1; break; }
            if (ch < 0x20u) return 0;
            j += 1;
        }
        int match = 0;
        if (!has_escape) {
            if (j >= n) return 0;
            const int64_t raw_len = j - (i + 1);
            match = raw_len == key_len && (key_len == 0 || memcmp(t + i + 1, key, (size_t)key_len) == 0);
            i = j + 1;
        } else {
            ae_str name;
            if (!ae_json_decode(t, n, &i, &name, line, column)) return 0;
            match = name.len == key_len && memcmp(name.ptr, key, (size_t)key_len) == 0;
            ae_str_release(&name);
        }
        ae_json_ws(t, n, &i);
        if (i >= n || t[i] != ':') return 0;
        i += 1;
        ae_json_ws(t, n, &i);
        const int64_t start = i;
        if (!ae_json_skip_value(t, n, &i, 0)) return 0;
        if (match) { *vs = start; *ve = i; *found = 1; return 1; }
        ae_json_ws(t, n, &i);
        if (i >= n) return 0;
        if (t[i] == ',') { i += 1; continue; }
        if (t[i] == '}') { *pos = i + 1; return 1; }
        return 0;
    }
}
static inline int ae_json_element(const char *t, int64_t n, int64_t *pos, int64_t index, int64_t *vs, int64_t *ve, int *found) {
    *found = 0;
    int64_t i = *pos;
    if (i >= n || t[i] != '[') return 0;
    i += 1;
    ae_json_ws(t, n, &i);
    if (i < n && t[i] == ']') { *pos = i + 1; return 1; }
    int64_t k = 0;
    for (;;) {
        ae_json_ws(t, n, &i);
        const int64_t start = i;
        if (!ae_json_skip_value(t, n, &i, 0)) return 0;
        if (k == index) { *vs = start; *ve = i; *found = 1; return 1; }
        k += 1;
        ae_json_ws(t, n, &i);
        if (i >= n) return 0;
        if (t[i] == ',') { i += 1; continue; }
        if (t[i] == ']') { *pos = i + 1; return 1; }
        return 0;
    }
}
// Validates the path on its own first, so a typo in the path is reported as a
// path error even when the document would have failed on the same segment.
static inline int ae_json_path_check(const char *path, int64_t plen, char *why, size_t why_cap) {
    int64_t p = 0;
    while (p < plen) {
        if (path[p] == '[') {
            const int64_t open = p;
            p += 1;
            int digits = 0;
            while (p < plen && path[p] >= '0' && path[p] <= '9') { p += 1; digits += 1; }
            if (digits == 0 || p >= plen || path[p] != ']') {
                snprintf(why, why_cap, "path index at byte %lld needs digits and a closing ']'", (long long)open);
                return 0;
            }
            p += 1;
            if (p < plen && path[p] == '.') {
                p += 1;
                if (p >= plen) { snprintf(why, why_cap, "path ends with '.'"); return 0; }
            }
            continue;
        }
        const int64_t kstart = p;
        while (p < plen && path[p] != '.' && path[p] != '[') p += 1;
        if (p == kstart) {
            snprintf(why, why_cap, "path has an empty segment at byte %lld", (long long)kstart);
            return 0;
        }
        if (p < plen && path[p] == '.') {
            p += 1;
            if (p >= plen) { snprintf(why, why_cap, "path ends with '.'"); return 0; }
        }
    }
    return 1;
}
// Path grammar: `key`, `key.sub`, `key[2].sub`, `[0].key`. A segment is a run of
// bytes up to the next '.' or '['; keys are compared after unescaping.
static inline int ae_json_locate(const char *t, int64_t n, const char *path, int64_t plen, int64_t *vs, int64_t *ve, int *kind, char *why, size_t why_cap, size_t line, size_t column) {
    if (!ae_json_path_check(path, plen, why, why_cap)) return AE_JSON_SYNTAX;
    int64_t pos = 0;
    ae_json_ws(t, n, &pos);
    const int64_t start0 = pos;
    if (!ae_json_skip_value(t, n, &pos, 0)) {
        snprintf(why, why_cap, "JSON syntax error near byte %lld", (long long)start0);
        return AE_JSON_SYNTAX;
    }
    int64_t start = start0;
    int64_t end = pos;
    int current = ae_json_kind(t, n, start);
    int64_t p = 0;
    while (p < plen) {
        if (path[p] == '[') {
            const int64_t open = p;
            p += 1;
            int64_t index = 0;
            int digits = 0;
            while (p < plen && path[p] >= '0' && path[p] <= '9' && digits < 10) { index = index * 10 + (path[p] - '0'); p += 1; digits += 1; }
            if (digits == 0 || p >= plen || path[p] != ']') {
                snprintf(why, why_cap, "path index at byte %lld needs digits and a closing ']'", (long long)open);
                return AE_JSON_SYNTAX;
            }
            p += 1;
            if (current != AE_JSON_ARRAY) {
                snprintf(why, why_cap, "path segment [%lld] needs an array, found %s", (long long)index, ae_json_kind_name(current));
                return AE_JSON_EXPECTED;
            }
            int64_t cursor = start;
            int found = 0;
            if (!ae_json_element(t, n, &cursor, index, &start, &end, &found)) {
                snprintf(why, why_cap, "JSON syntax error while reading an array element");
                return AE_JSON_SYNTAX;
            }
            if (!found) {
                snprintf(why, why_cap, "path segment [%lld] is past the end of the array", (long long)index);
                return AE_JSON_MISSING;
            }
        } else {
            const int64_t kstart = p;
            while (p < plen && path[p] != '.' && path[p] != '[') p += 1;
            const int64_t klen = p - kstart;
            if (klen == 0) {
                snprintf(why, why_cap, "path has an empty segment at byte %lld", (long long)kstart);
                return AE_JSON_SYNTAX;
            }
            if (current != AE_JSON_OBJECT) {
                snprintf(why, why_cap, "path segment '%.*s' needs an object, found %s", (int)klen, path + kstart, ae_json_kind_name(current));
                return AE_JSON_EXPECTED;
            }
            int64_t cursor = start;
            int found = 0;
            if (!ae_json_member(t, n, &cursor, path + kstart, klen, &start, &end, &found, line, column)) {
                snprintf(why, why_cap, "JSON syntax error while reading a member");
                return AE_JSON_SYNTAX;
            }
            if (!found) {
                snprintf(why, why_cap, "no member named '%.*s'", (int)klen, path + kstart);
                return AE_JSON_MISSING;
            }
        }
        current = ae_json_kind(t, n, start);
        if (p < plen) {
            if (path[p] != '.' && path[p] != '[') {
                snprintf(why, why_cap, "path segment ends unexpectedly at byte %lld", (long long)p);
                return AE_JSON_SYNTAX;
            }
            if (path[p] == '.') {
                p += 1;
                if (p >= plen) {
                    snprintf(why, why_cap, "path ends with '.'");
                    return AE_JSON_SYNTAX;
                }
            }
        }
    }
    *vs = start;
    *ve = end;
    *kind = current;
    return AE_JSON_OK;
}
static inline int ae_json_count(const char *t, int64_t n, int64_t start, int kind) {
    int64_t i = start + 1;
    int64_t count = 0;
    const char close = kind == AE_JSON_OBJECT ? '}' : ']';
    ae_json_ws(t, n, &i);
    if (i < n && t[i] == close) return 0;
    for (;;) {
        ae_json_ws(t, n, &i);
        if (kind == AE_JSON_OBJECT) {
            if (!ae_json_skip_string(t, n, &i)) return -1;
            ae_json_ws(t, n, &i);
            if (i >= n || t[i] != ':') return -1;
            i += 1;
        }
        if (!ae_json_skip_value(t, n, &i, 0)) return -1;
        count += 1;
        ae_json_ws(t, n, &i);
        if (i >= n) return -1;
        if (t[i] == ',') { i += 1; continue; }
        if (t[i] == close) return count;
        return -1;
    }
}
static inline ae_json_read_result ae_json_get(ae_str doc, ae_str path, size_t line, size_t column) {

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    if (ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) != AE_JSON_OK) {
        ae_json_read_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    ae_str value;
    if (kind == AE_JSON_STRING) {
        int64_t at = vs;
        if (!ae_json_decode(doc.ptr, doc.len, &at, &value, line, column)) {
            ae_json_read_result out = { 1, { .v1 = { ae_json_error("JSON string could not be decoded") } } };
            return out;
        }
    } else {
        value = ae_str_alloc_copy(doc.ptr + vs, ve - vs);
    }
    ae_json_read_result out = { 0, { .v0 = { value } } };
    return out;
}
static inline ae_json_int_result ae_json_int(ae_str doc, ae_str path, size_t line, size_t column) {

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    if (ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) != AE_JSON_OK) {
        ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    if (kind != AE_JSON_NUMBER) {
        snprintf(why, sizeof why, "'%.*s' is %s, not a number", (int)path.len, path.ptr, ae_json_kind_name(kind));
        ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    int64_t i = vs;
    int negative = 0;
    if (i < ve && doc.ptr[i] == '-') { negative = 1; i += 1; }
    if (i >= ve) {
        snprintf(why, sizeof why, "'%.*s' is not an integer", (int)path.len, path.ptr);
        ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    int64_t value = 0;
    for (; i < ve; i++) {
        const char d = doc.ptr[i];
        if (d < '0' || d > '9') {
            // A fraction or exponent is a real number; this reader has no float type.
            snprintf(why, sizeof why, "'%.*s' is not an integer", (int)path.len, path.ptr);
            ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
            return out;
        }
        const int digit = d - '0';
        if (value > (INT64_MAX - digit) / 10) {
            snprintf(why, sizeof why, "'%.*s' does not fit in i64", (int)path.len, path.ptr);
            ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
            return out;
        }
        value = value * 10 + digit;
    }
    ae_json_int_result out = { 0, { .v0 = { negative ? -value : value } } };
    return out;
}
static inline ae_json_bool_result ae_json_bool(ae_str doc, ae_str path, size_t line, size_t column) {

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    if (ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) != AE_JSON_OK) {
        ae_json_bool_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    const int64_t width = ve - vs;
    bool value = false;
    if (kind == AE_JSON_BOOL && width == 4 && memcmp(doc.ptr + vs, "true", 4) == 0) value = true;
    else if (!(kind == AE_JSON_BOOL && width == 5 && memcmp(doc.ptr + vs, "false", 5) == 0)) {
        snprintf(why, sizeof why, "'%.*s' is %s, not a boolean", (int)path.len, path.ptr, ae_json_kind_name(kind));
        ae_json_bool_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    ae_json_bool_result out = { 0, { .v0 = { value } } };
    return out;
}
static inline ae_json_int_result ae_json_len(ae_str doc, ae_str path, size_t line, size_t column) {

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    if (ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) != AE_JSON_OK) {
        ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    if (kind != AE_JSON_ARRAY && kind != AE_JSON_OBJECT) {
        snprintf(why, sizeof why, "'%.*s' is %s; only arrays and objects have a member count", (int)path.len, path.ptr, ae_json_kind_name(kind));
        ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    const int64_t count = ae_json_count(doc.ptr, doc.len, vs, kind);
    if (count < 0) {
        ae_json_int_result out = { 1, { .v1 = { ae_json_error("JSON syntax error while counting members") } } };
        return out;
    }
    ae_json_int_result out = { 0, { .v0 = { count } } };
    return out;
}
static inline bool ae_json_has(ae_str doc, ae_str path, size_t line, size_t column) {

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    return ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) == AE_JSON_OK;
}


// Child processes (ADR-0238): stdout and stderr share one pipe, so the
// child's own write order survives; a second CLOEXEC pipe tells "could not
// start the program" apart from a child that exits 127. A non-zero exit
// status is a result, not an error.
typedef struct { int64_t status; int64_t code; ae_str output; ae_str error; } ae_command_result;
static inline ae_command_result ae_command_ok_value(ae_str output, int64_t code) {
    ae_command_result out;
    out.status = 0;
    out.code = code;
    out.output = output;
    out.error = ae_str_from_parts("", 0, false);
    return out;
}
static inline ae_command_result ae_command_fail_value(ae_str error) {
    ae_command_result out;
    out.status = 1;
    out.code = 0;
    out.output = ae_str_from_parts("", 0, false);
    out.error = error;
    return out;
}
static inline ae_str ae_command_literal(const char *text) {
    return ae_str_alloc_copy(text, (int64_t)strlen(text));
}
static inline ae_str ae_command_status_error(const char *what, unsigned long code) {
    char buffer[160];
    const int length = snprintf(buffer, sizeof buffer, "%s (status %lu)", what, code);
    if (length < 0) return ae_command_literal(what);
    const int64_t used = length < (int)sizeof buffer ? (int64_t)length : (int64_t)sizeof buffer - 1;
    return ae_str_alloc_copy(buffer, used);
}
#ifndef _WIN32
static inline ae_command_result ae_run_command_value(ae_str program, ae_vec *args, size_t line, size_t column) {
    int fds[2];
    if (pipe(fds) != 0) return ae_command_fail_value(ae_io_error());
    int errors[2];
    if (pipe(errors) != 0) {
        const ae_str failure = ae_io_error();
        close(fds[0]);
        close(fds[1]);
        return ae_command_fail_value(failure);
    }
    (void)fcntl(errors[1], F_SETFD, FD_CLOEXEC);
    const pid_t pid = fork();
    if (pid < 0) {
        const ae_str failure = ae_io_error();
        close(fds[0]);
        close(fds[1]);
        close(errors[0]);
        close(errors[1]);
        return ae_command_fail_value(failure);
    }
    if (pid == 0) {
        if (dup2(fds[1], STDOUT_FILENO) < 0 || dup2(fds[1], STDERR_FILENO) < 0) _exit(127);
        close(fds[0]);
        close(fds[1]);
        close(errors[0]);
        char **argv = (char **)malloc(sizeof(char *) * (size_t)(args->len + 2));
        if (!argv) _exit(127);
        argv[0] = (char *)program.ptr;
        for (int64_t i = 0; i < args->len; i++) {
            argv[i + 1] = (char *)((ae_str *)ae_vec_at(args, i, line, column))->ptr;
        }
        argv[args->len + 1] = NULL;
        execvp(program.ptr, argv);
        const int code = errno;
        (void)!write(errors[1], &code, sizeof code);
        _exit(127);
    }
    close(fds[1]);
    close(errors[1]);
    int exec_error = 0;
    ssize_t reported = 0;
    do {
        reported = read(errors[0], &exec_error, sizeof exec_error);
    } while (reported < 0 && errno == EINTR);
    close(errors[0]);
    if (reported == (ssize_t)sizeof exec_error) {
        int ignored = 0;
        close(fds[0]);
        while (waitpid(pid, &ignored, 0) < 0 && errno == EINTR) {}
        return ae_command_fail_value(ae_command_status_error("cannot start the program", (unsigned long)exec_error));
    }
    int64_t capacity = 4096;
    int64_t length = 0;
    char *buffer = (char *)ae_std_alloc(capacity, (int64_t)line, (int64_t)column);
    for (;;) {
        if (length == capacity) {
            char *grown = (char *)ae_std_alloc(capacity * 2, (int64_t)line, (int64_t)column);
            memcpy(grown, buffer, (size_t)length);
            free(buffer);
            buffer = grown;
            capacity = capacity * 2;
        }
        const ssize_t got = read(fds[0], buffer + length, (size_t)(capacity - length));
        if (got < 0) {
            if (errno == EINTR) continue;
            const ae_str failure = ae_io_error();
            free(buffer);
            close(fds[0]);
            return ae_command_fail_value(failure);
        }
        if (got == 0) break;
        length += got;
    }
    close(fds[0]);
    buffer[length] = 0;
    int status = 0;
    for (;;) {
        if (waitpid(pid, &status, 0) >= 0) break;
        if (errno != EINTR) {
            const ae_str failure = ae_io_error();
            free(buffer);
            return ae_command_fail_value(failure);
        }
    }
    // A signaled child is reported the way a shell reports it.
    const int64_t code = WIFEXITED(status) ? (int64_t)WEXITSTATUS(status)
                                           : (int64_t)(128 + (WIFSIGNALED(status) ? WTERMSIG(status) : 0));
    return ae_command_ok_value(ae_str_from_parts(buffer, length, true), code);
}
#else
// The Win32 path declares the few kernel32 entry points it needs instead of
// including <windows.h>, whose prototypes would collide with the fiber,
// thread and lock declarations elsewhere in this preamble.
typedef struct {
    unsigned long cb;
    wchar_t *lpReserved;
    wchar_t *lpDesktop;
    wchar_t *lpTitle;
    unsigned long dwX;
    unsigned long dwY;
    unsigned long dwXSize;
    unsigned long dwYSize;
    unsigned long dwXCountChars;
    unsigned long dwYCountChars;
    unsigned long dwFillAttribute;
    unsigned long dwFlags;
    unsigned short wShowWindow;
    unsigned short cbReserved2;
    unsigned char *lpReserved2;
    void *hStdInput;
    void *hStdOutput;
    void *hStdError;
} ae_startup_info;
typedef struct {
    void *hProcess;
    void *hThread;
    unsigned long process_id;
    unsigned long thread_id;
} ae_process_info;
extern int CreatePipe(void **read_pipe, void **write_pipe, void *attributes, unsigned long size);
extern int SetHandleInformation(void *object, unsigned long mask, unsigned long flags);
extern void *GetStdHandle(unsigned long which);
extern int CreateProcessW(wchar_t *application, wchar_t *command, void *process_attributes,
                          void *thread_attributes, int inherit_handles, unsigned long flags,
                          void *environment, wchar_t *directory, void *startup,
                          void *info);
extern int ReadFile(void *file, void *buffer, unsigned long bytes, unsigned long *read, void *overlapped);
extern int GetExitCodeProcess(void *process, unsigned long *code);
extern unsigned long GetLastError(void);
extern unsigned long WaitForSingleObject(void *handle, unsigned long milliseconds);
extern int CloseHandle(void *handle);
static inline ae_command_result ae_run_command_value(ae_str program, ae_vec *args, size_t line, size_t column) {
    // Quotes and trailing backslashes are refused instead of escaped: guessing
    // the quoting rules wrong silently changes what the child runs.
    for (int64_t i = 0; i < args->len; i++) {
        const ae_str arg = *(ae_str *)ae_vec_at(args, i, line, column);
        for (int64_t k = 0; k < arg.len; k++) {
            if (arg.ptr[k] == '"') {
                return ae_command_fail_value(ae_command_literal("command arguments must not contain a double quote"));
            }
        }
        if (arg.len > 0 && arg.ptr[arg.len - 1] == '\\') {
            return ae_command_fail_value(ae_command_literal("command arguments must not end with a backslash"));
        }
    }
    for (int64_t k = 0; k < program.len; k++) {
        if (program.ptr[k] == '"') {
            return ae_command_fail_value(ae_command_literal("the program name must not contain a double quote"));
        }
    }
    int64_t width = program.len + 3;
    for (int64_t i = 0; i < args->len; i++) {
        width += ((ae_str *)ae_vec_at(args, i, line, column))->len + 3;
    }
    char *command = (char *)ae_std_alloc(width, (int64_t)line, (int64_t)column);
    int64_t at = 0;
    command[at++] = '"';
    memcpy(command + at, program.ptr, (size_t)program.len);
    at += program.len;
    command[at++] = '"';
    for (int64_t i = 0; i < args->len; i++) {
        const ae_str arg = *(ae_str *)ae_vec_at(args, i, line, column);
        bool spaced = false;
        for (int64_t k = 0; k < arg.len; k++) {
            if (arg.ptr[k] == ' ' || arg.ptr[k] == '\t') { spaced = true; break; }
        }
        command[at++] = ' ';
        if (spaced) command[at++] = '"';
        memcpy(command + at, arg.ptr, (size_t)arg.len);
        at += arg.len;
        if (spaced) command[at++] = '"';
    }
    command[at] = 0;
    const int needed = MultiByteToWideChar(65001, 0, command, -1, NULL, 0);
    wchar_t *wide = NULL;
    if (needed > 0) {
        wide = (wchar_t *)ae_std_alloc((int64_t)(sizeof(wchar_t) * (size_t)needed), (int64_t)line, (int64_t)column);
        if (MultiByteToWideChar(65001, 0, command, -1, wide, needed) <= 0) {
            free(wide);
            wide = NULL;
        }
    }
    free(command);
    if (!wide) return ae_command_fail_value(ae_command_literal("out of memory"));
    void *read_end = NULL;
    void *write_end = NULL;
    if (!CreatePipe(&read_end, &write_end, NULL, 0)) {
        free(wide);
        return ae_command_fail_value(ae_command_status_error("cannot create a pipe", GetLastError()));
    }
    // CreatePipe with no security attributes makes both ends private; the
    // child needs the write end, so mark that one inheritable.
    (void)SetHandleInformation(write_end, 1u, 1u);
    ae_startup_info startup;
    memset(&startup, 0, sizeof startup);
    startup.cb = (unsigned long)sizeof startup;
    startup.dwFlags = 256u; // STARTF_USESTDHANDLES
    startup.hStdInput = GetStdHandle(0xFFFFFFF6u); // STD_INPUT_HANDLE
    startup.hStdOutput = write_end;
    startup.hStdError = write_end;
    ae_process_info process;
    memset(&process, 0, sizeof process);
    const int started = CreateProcessW(NULL, wide, NULL, NULL, 1, 0x08000000u, NULL, NULL, &startup, &process);
    const unsigned long failure = started ? 0 : GetLastError();
    free(wide);
    CloseHandle(write_end);
    if (!started) {
        CloseHandle(read_end);
        return ae_command_fail_value(ae_command_status_error("cannot start the program", failure));
    }
    CloseHandle(process.hThread);
    int64_t capacity = 4096;
    int64_t length = 0;
    char *buffer = (char *)ae_std_alloc(capacity, (int64_t)line, (int64_t)column);
    for (;;) {
        if (length == capacity) {
            char *grown = (char *)ae_std_alloc(capacity * 2, (int64_t)line, (int64_t)column);
            memcpy(grown, buffer, (size_t)length);
            free(buffer);
            buffer = grown;
            capacity = capacity * 2;
        }
        unsigned long got = 0;
        const int64_t room = capacity - length;
        const unsigned long request = (unsigned long)(room > 0x7FFFFFFF ? 0x7FFFFFFF : room);
        if (!ReadFile(read_end, buffer + length, request, &got, NULL)) {
            const unsigned long code = GetLastError();
            if (code == 109u) break; // ERROR_BROKEN_PIPE: the child closed its end
            const ae_str failure = ae_command_status_error("cannot read the program output", code);
            free(buffer);
            CloseHandle(read_end);
            CloseHandle(process.hProcess);
            return ae_command_fail_value(failure);
        }
        if (got == 0) break;
        length += (int64_t)got;
    }
    CloseHandle(read_end);
    buffer[length] = 0;
    (void)WaitForSingleObject(process.hProcess, 0xFFFFFFFFu);
    unsigned long status = 0;
    (void)GetExitCodeProcess(process.hProcess, &status);
    CloseHandle(process.hProcess);
    return ae_command_ok_value(ae_str_from_parts(buffer, length, true), (int64_t)status);
}
#endif
// Cooperative task executor (spec/concurrency.md, ADR-0218): tasks are
// stackful coroutines. Win32 uses fibers; POSIX uses C11 threads with a
// turnstile so exactly one task runs at a time until it yields.
#ifndef _WIN32
#include <threads.h>
#endif
// unit: ae_task_entry_fn
typedef void (*ae_task_entry_fn)(void *);
// unit: ae_exec ae_task_node ae_exec_state ae_task_sched_fiber ae_task_in_task ae_task_current
#ifdef _WIN32
extern void *ConvertThreadToFiber(void *param);
extern void *CreateFiber(size_t stack, void (*start)(void *), void *param);
extern void SwitchToFiber(void *fiber);
extern void DeleteFiber(void *fiber);
extern int ConvertFiberToThread(void);
#endif
typedef struct { void *state; } ae_exec;
typedef struct ae_task_node {
    ae_task_entry_fn entry;
    void *ctx;
#ifdef _WIN32
    void *fiber;
#else
    thrd_t thrd;
    mtx_t mu;
    cnd_t cv;
    int started;
    int turn;
#endif
    int done;
    struct ae_task_node *next;
} ae_task_node;
typedef struct {
    ae_task_node *head;
    ae_task_node *tail;
} ae_exec_state;
#ifdef _WIN32
static _Thread_local void *ae_task_sched_fiber = NULL;
static _Thread_local int ae_task_in_task = 0;
#else
static _Thread_local ae_task_node *ae_task_current = NULL;
#endif
// unit: -
#ifdef _WIN32
static void ae_task_trampoline(void *param) {
    ae_task_node *node = (ae_task_node *)param;
    node->entry(node->ctx);
    node->done = 1;
    SwitchToFiber(ae_task_sched_fiber);
}
#else
static int ae_task_trampoline_posix(void *param) {
    ae_task_node *node = (ae_task_node *)param;
    ae_task_current = node;
    mtx_lock(&node->mu);
    while (!node->turn) cnd_wait(&node->cv, &node->mu);
    mtx_unlock(&node->mu);
    node->entry(node->ctx);
    mtx_lock(&node->mu);
    node->done = 1;
    node->turn = 0;
    cnd_signal(&node->cv);
    mtx_unlock(&node->mu);
    ae_task_current = NULL;
    return 0;
}
#endif
static inline void ae_task_yield(void) {
#ifdef _WIN32
    if (ae_task_in_task && ae_task_sched_fiber) {
        SwitchToFiber(ae_task_sched_fiber);
    }
#else
    ae_task_node *node = ae_task_current;
    if (!node) return;
    mtx_lock(&node->mu);
    node->turn = 0;
    cnd_signal(&node->cv);
    while (!node->turn) cnd_wait(&node->cv, &node->mu);
    mtx_unlock(&node->mu);
#endif
}
static inline ae_exec ae_exec_new(void) {
    ae_exec_state *s = (ae_exec_state *)calloc(1, sizeof(ae_exec_state));
    if (!s) ae_trap("out of memory");
    ae_exec value = { s };
    return value;
}
static inline void ae_task_spawn(ae_exec ex, ae_task_entry_fn entry, void *ctx) {
    ae_exec_state *s = (ae_exec_state *)ex.state;
    ae_task_node *node = (ae_task_node *)calloc(1, sizeof(ae_task_node));
    if (!node) ae_trap("out of memory");
    node->entry = entry;
    node->ctx = ctx;
#ifndef _WIN32
    mtx_init(&node->mu, mtx_plain);
    cnd_init(&node->cv);
#endif
    if (s->tail) {
        s->tail->next = node;
        s->tail = node;
    } else {
        s->head = s->tail = node;
    }
}
static inline int64_t ae_exec_run(ae_exec ex) {
    ae_exec_state *s = (ae_exec_state *)ex.state;
#ifdef _WIN32
    void *prev_sched = ae_task_sched_fiber;
    int converted = 0;
    if (!ae_task_sched_fiber) {
        void *f = ConvertThreadToFiber(NULL);
        if (f) {
            ae_task_sched_fiber = f;
            converted = 1;
        }
    }
    int64_t completed = 0;
    while (s->head) {
        ae_task_node *node = s->head;
        s->head = node->next;
        if (!s->head) s->tail = NULL;
        node->next = NULL;
        if (!node->fiber) {
            node->fiber = CreateFiber(65536, ae_task_trampoline, node);
            if (!node->fiber) ae_trap("out of memory");
        }
        ae_task_in_task = 1;
        SwitchToFiber(node->fiber);
        ae_task_in_task = 0;
        if (node->done) {
            DeleteFiber(node->fiber);
            free(node->ctx);
            free(node);
            completed += 1;
        } else if (s->tail) {
            s->tail->next = node;
            s->tail = node;
        } else {
            s->head = s->tail = node;
        }
    }
    ae_task_sched_fiber = prev_sched;
    if (converted) ConvertFiberToThread();
    return completed;
#else
    int64_t completed = 0;
    while (s->head) {
        ae_task_node *node = s->head;
        s->head = node->next;
        if (!s->head) s->tail = NULL;
        node->next = NULL;
        if (!node->started) {
            node->started = 1;
            if (thrd_create(&node->thrd, ae_task_trampoline_posix, node) != thrd_success) {
                ae_trap("task thread creation failed");
            }
        }
        mtx_lock(&node->mu);
        node->turn = 1;
        cnd_signal(&node->cv);
        while (node->turn && !node->done) cnd_wait(&node->cv, &node->mu);
        mtx_unlock(&node->mu);
        if (node->done) {
            thrd_join(node->thrd, NULL);
            free(node->ctx);
            mtx_destroy(&node->mu);
            cnd_destroy(&node->cv);
            free(node);
            completed += 1;
        } else if (s->tail) {
            s->tail->next = node;
            s->tail = node;
        } else {
            s->head = s->tail = node;
        }
    }
    return completed;
#endif
}

#ifndef _WIN32
#include <dlfcn.h>
#endif
#define AE_BACKTRACE_FRAMES 64
static int ae_backtrace_requested(void) {
    const char *trace = getenv("AE_BACKTRACE");
    return trace && *trace && *trace != '0';
}

static void ae_backtrace_capture(void **frames, unsigned short *count) {
#ifdef _WIN32
    extern unsigned short __stdcall RtlCaptureStackBackTrace(unsigned long frames_to_skip, unsigned long frames_to_capture, void **frames, unsigned long *hash);
    *count = RtlCaptureStackBackTrace(0, AE_BACKTRACE_FRAMES, frames, NULL);
#else
    const int got = backtrace(frames, AE_BACKTRACE_FRAMES);
    *count = got < 0 ? 0 : (unsigned short)got;
#endif
}

static void ae_backtrace_write(void *const *frames, unsigned short count) {
    if (count == 0) return;
    fprintf(stderr, "ae: backtrace:\n");
#ifdef _WIN32
    for (unsigned short i = 0; i < count; i++) fprintf(stderr, "  %p\n", frames[i]);
#else
    // addr2line turns the runtime frames into function + file:line pairs when
    // the binary was built with debug info; a stripped binary falls back to
    // module+offset so the trace still identifies the failing component.
    for (unsigned short i = 0; i < count; i++) {
        Dl_info info;
        if (dladdr(frames[i], &info) == 0 || info.dli_fname == NULL || info.dli_fbase == NULL) {
            fprintf(stderr, "  %p\n", frames[i]);
            continue;
        }
        const unsigned long offset = (unsigned long)((const char *)frames[i] - (const char *)info.dli_fbase);
        char cmd[4600];
        snprintf(cmd, sizeof cmd, "addr2line -f -C -e '%s' 0x%lx 2>/dev/null", info.dli_fname, offset);
        FILE *proc = popen(cmd, "r");
        if (proc == NULL) {
            fprintf(stderr, "  %s+0x%lx\n", info.dli_fname, offset);
            continue;
        }
        char function[512] = {0};
        char location[1024] = {0};
        if (fgets(function, sizeof function, proc) == NULL || fgets(location, sizeof location, proc) == NULL) {
            pclose(proc);
            fprintf(stderr, "  %s+0x%lx\n", info.dli_fname, offset);
            continue;
        }
        pclose(proc);
        function[strcspn(function, "\r\n")] = 0;
        location[strcspn(location, "\r\n")] = 0;
        if (strcmp(function, "??") == 0 && (strcmp(location, "??:0") == 0 || strcmp(location, "??:?") == 0)) {
            fprintf(stderr, "  %s+0x%lx\n", info.dli_fname, offset);
        } else {
            fprintf(stderr, "  %s (%s+0x%lx)\n", location, function, offset);
        }
    }
#endif
}

// OS threads (spec/concurrency.md §12): spawn runs a void fn(void*) on an
// operating-system thread; the language layer packages the typed return value
// and captured slots into the context, and wait joins before reading them
// out. A child failure is recorded on its handle instead of ending the
// process; the first join that observes it reports and exits, matching an
// immediate abort at the observation point.
// unit: ae_thread_spawn_ctx ae_thread_join ae_thread_handle ae_thread_check_latch ae_thread_hook_installed
#define AE_HAS_THREADS 1
#ifdef _WIN32
extern void ExitThread(unsigned long exit_code);
#else
#include <threads.h>
#endif
typedef struct {
    int failed;
    const char *message;
    size_t line;
    size_t column;
    void *frames[AE_BACKTRACE_FRAMES];
    unsigned short frame_count;
} ae_thread_failure;
static _Thread_local ae_thread_failure *ae_thread_current_failure = NULL;
static ae_thread_failure ae_thread_latched = { 0 };
typedef void (*ae_thread_entry_fn)(void *);
typedef struct { ae_thread_entry_fn fn; void *ctx; ae_thread_failure *failure; } ae_thread_job;
typedef struct { void *native; void *ctx; } ae_thread_slot;
static int ae_thread_hook_installed = 0;
#ifdef _WIN32
typedef struct { void *native; ae_thread_failure failure; } ae_thread_handle;
struct _SECURITY_ATTRIBUTES;
extern void *CreateThread(struct _SECURITY_ATTRIBUTES *attributes, size_t stack, unsigned long (*start)(void *), void *parameter, unsigned long flags, unsigned long *id);
extern unsigned long WaitForSingleObject(void *handle, unsigned long milliseconds);
extern int CloseHandle(void *handle);
static unsigned long ae_thread_body(void *raw) {
    ae_thread_job *job = (ae_thread_job *)raw;
    ae_thread_current_failure = job->failure;
    job->fn(job->ctx);
    ae_thread_current_failure = NULL;
    free(raw);
    return 0;
}
#else
typedef struct { thrd_t native; ae_thread_failure failure; } ae_thread_handle;
static int ae_thread_body(void *raw) {
    ae_thread_job *job = (ae_thread_job *)raw;
    ae_thread_current_failure = job->failure;
    job->fn(job->ctx);
    ae_thread_current_failure = NULL;
    free(raw);
    return 0;
}
#endif
static void ae_thread_report_failure(const ae_thread_failure *failure) {
    fprintf(stderr, "ae:%zu:%zu: %s\n", failure->line, failure->column, failure->message);
    ae_backtrace_write(failure->frames, failure->frame_count);
    fflush(stdout);
    _Exit(1);
}
static void ae_thread_check_latch(void) {
    if (ae_thread_latched.failed) ae_thread_report_failure(&ae_thread_latched);
}
// unit: -
static inline ae_thread_slot *ae_thread_spawn_ctx(ae_thread_entry_fn entry, void *ctx) {
    ae_thread_handle *handle = (ae_thread_handle *)malloc(sizeof(ae_thread_handle));
    if (!handle) return NULL;
    handle->failure.failed = 0;
    handle->failure.message = NULL;
    handle->failure.line = 0;
    handle->failure.column = 0;
    handle->failure.frame_count = 0;
    ae_thread_job *job = (ae_thread_job *)malloc(sizeof(ae_thread_job));
    if (!job) {
        free(handle);
        return NULL;
    }
    job->fn = entry;
    job->ctx = ctx;
    job->failure = &handle->failure;
    if (!ae_thread_hook_installed) {
        atexit(ae_thread_check_latch);
        ae_thread_hook_installed = 1;
    }
#ifdef _WIN32
    handle->native = CreateThread(NULL, 0, ae_thread_body, job, 0, NULL);
    if (!handle->native) {
        free(job);
        free(handle);
        return NULL;
    }
#else
    if (thrd_create(&handle->native, ae_thread_body, job) != thrd_success) {
        free(job);
        free(handle);
        return NULL;
    }
#endif
    ae_thread_slot *slot = (ae_thread_slot *)malloc(sizeof(ae_thread_slot));
    if (!slot) return NULL;
    slot->native = handle;
    slot->ctx = ctx;
    return slot;
}
static inline bool ae_thread_join(void *opaque) {
    ae_thread_handle *handle = (ae_thread_handle *)opaque;
    if (!handle) return false;
#ifdef _WIN32
    if (WaitForSingleObject(handle->native, 0xFFFFFFFFu) != 0) return false;
    CloseHandle(handle->native);
#else
    if (thrd_join(handle->native, NULL) != thrd_success) return false;
#endif
    if (handle->failure.failed) {
        ae_thread_failure failure = handle->failure;
        ae_thread_latched.failed = 0;
        ae_thread_report_failure(&failure);
    }
    free(handle);
    return true;
}
static inline void ae_thread_release(ae_thread_slot **slot) {
    if (slot && *slot) {
        free(*slot);
        *slot = NULL;
    }
}
static inline ae_thread_slot *ae_thread_take(ae_thread_slot **slot) {
    ae_thread_slot *value = *slot;
    *slot = NULL;
    return value;
}
static _Noreturn void ae_fail_at(const char *msg, size_t line, size_t column) {
#ifdef AE_HAS_THREADS
    if (ae_thread_current_failure) {
        ae_thread_current_failure->failed = 1;
        ae_thread_current_failure->message = msg;
        ae_thread_current_failure->line = line;
        ae_thread_current_failure->column = column;
        if (ae_backtrace_requested()) {
            ae_backtrace_capture(ae_thread_current_failure->frames, &ae_thread_current_failure->frame_count);
        }
        ae_thread_latched = *ae_thread_current_failure;
#ifdef _WIN32
        ExitThread(1);
#else
        thrd_exit(1);
#endif
    }
#endif
    fprintf(stderr, "ae:%zu:%zu: %s\n", line, column, msg);
    if (ae_backtrace_requested()) {
        void *frames[64];
        unsigned short count = 0;
        ae_backtrace_capture(frames, &count);
        ae_backtrace_write(frames, count);
    }
    fflush(stdout);
    exit(1);
}

// Shared boxes: copy-semantics handles share one allocation for the process
// lifetime; the registry releases them at exit instead of leaking permanently.
#define AE_SHARED_UNUSED AE_LOCK_UNUSED
typedef struct { void *box; } ae_shared;
static void **ae_shared_registry AE_SHARED_UNUSED = NULL;
static size_t ae_shared_registry_len AE_SHARED_UNUSED = 0;
static size_t ae_shared_registry_cap AE_SHARED_UNUSED = 0;
static int ae_shared_cleanup_installed AE_SHARED_UNUSED = 0;
static atomic_flag ae_shared_registry_lock AE_SHARED_UNUSED = ATOMIC_FLAG_INIT;
static void ae_shared_cleanup(void) {
    for (size_t i = 0; i < ae_shared_registry_len; i++) free(ae_shared_registry[i]);
    free(ae_shared_registry);
    ae_shared_registry = NULL;
    ae_shared_registry_len = 0;
    ae_shared_registry_cap = 0;
}
static void ae_shared_register(void *box) {
    while (atomic_flag_test_and_set_explicit(&ae_shared_registry_lock, memory_order_acquire)) {}
    if (ae_shared_registry_len == ae_shared_registry_cap) {
        if (ae_shared_registry_cap > SIZE_MAX / sizeof(void *) / 2) {
            atomic_flag_clear_explicit(&ae_shared_registry_lock, memory_order_release);
            ae_trap("out of memory");
        }
        const size_t capacity = ae_shared_registry_cap == 0 ? 64 : ae_shared_registry_cap * 2;
        void **grown = (void **)realloc(ae_shared_registry, capacity * sizeof(void *));
        if (!grown) {
            atomic_flag_clear_explicit(&ae_shared_registry_lock, memory_order_release);
            ae_trap("out of memory");
        }
        ae_shared_registry = grown;
        ae_shared_registry_cap = capacity;
    }
    ae_shared_registry[ae_shared_registry_len++] = box;
    if (!ae_shared_cleanup_installed) {
        ae_shared_cleanup_installed = 1;
        atexit(ae_shared_cleanup);
    }
    atomic_flag_clear_explicit(&ae_shared_registry_lock, memory_order_release);
}
static inline ae_shared ae_shared_new(const void *value, size_t size) {
    void *box = malloc(size > 0 ? size : 1);
    if (!box) ae_trap("out of memory");
    if (size > 0) memcpy(box, value, size);
    ae_shared_register(box);
    ae_shared handle = { box };
    return handle;
}

// Mutexes and guards: one process-lifetime OS mutex behind a copy-semantics
// handle; mutex_lock returns an owned guard whose release unlocks it.
static void **ae_mutex_registry AE_LOCK_UNUSED = NULL;
static size_t ae_mutex_registry_len AE_LOCK_UNUSED = 0;
static size_t ae_mutex_registry_cap AE_LOCK_UNUSED = 0;
static int ae_mutex_cleanup_installed AE_LOCK_UNUSED = 0;
static atomic_flag ae_mutex_registry_lock AE_LOCK_UNUSED = ATOMIC_FLAG_INIT;
static void ae_mutex_cleanup(void) {
    for (size_t i = 0; i < ae_mutex_registry_len; i++) {
#ifdef _WIN32
        extern int CloseHandle(void *handle);
        (void)CloseHandle(ae_mutex_registry[i]);
#else
        mtx_destroy((mtx_t *)ae_mutex_registry[i]);
        free(ae_mutex_registry[i]);
#endif
    }
    free(ae_mutex_registry);
    ae_mutex_registry = NULL;
    ae_mutex_registry_len = 0;
    ae_mutex_registry_cap = 0;
}
static void ae_mutex_register(void *lock) {
    while (atomic_flag_test_and_set_explicit(&ae_mutex_registry_lock, memory_order_acquire)) {}
    if (ae_mutex_registry_len == ae_mutex_registry_cap) {
        if (ae_mutex_registry_cap > SIZE_MAX / sizeof(void *) / 2) {
            atomic_flag_clear_explicit(&ae_mutex_registry_lock, memory_order_release);
            ae_trap("out of memory");
        }
        const size_t capacity = ae_mutex_registry_cap == 0 ? 32 : ae_mutex_registry_cap * 2;
        void **grown = (void **)realloc(ae_mutex_registry, capacity * sizeof(void *));
        if (!grown) {
            atomic_flag_clear_explicit(&ae_mutex_registry_lock, memory_order_release);
            ae_trap("out of memory");
        }
        ae_mutex_registry = grown;
        ae_mutex_registry_cap = capacity;
    }
    ae_mutex_registry[ae_mutex_registry_len++] = lock;
    if (!ae_mutex_cleanup_installed) {
        ae_mutex_cleanup_installed = 1;
        atexit(ae_mutex_cleanup);
    }
    atomic_flag_clear_explicit(&ae_mutex_registry_lock, memory_order_release);
}
// unit: ae_mutex ae_guard ae_mutex_new ae_mutex_lock ae_mutex_unlock
#ifdef _WIN32
struct _SECURITY_ATTRIBUTES;
extern void *CreateMutexA(struct _SECURITY_ATTRIBUTES *attributes, int initial_owner, const char *name);
extern unsigned long WaitForSingleObject(void *handle, unsigned long milliseconds);
extern int ReleaseMutex(void *handle);
extern int CloseHandle(void *handle);
typedef struct { void *lock; } ae_mutex;
typedef struct { void *lock; } ae_guard;
static inline ae_mutex ae_mutex_new(void) {
    void *handle = CreateMutexA(NULL, 0, NULL);
    if (!handle) ae_trap("mutex_new failed");
    ae_mutex_register(handle);
    ae_mutex value = { handle };
    return value;
}
static inline ae_mutex ae_mutex_copy(ae_mutex m) { return m; }
static inline void ae_mutex_release(ae_mutex m) { (void)m; }
static inline ae_guard ae_mutex_lock(ae_mutex m) {
    WaitForSingleObject(m.lock, 0xFFFFFFFFu);
    ae_guard value = { m.lock };
    return value;
}
static inline void ae_mutex_unlock(ae_guard *g) {
    if (g->lock != NULL) {
        ReleaseMutex(g->lock);
        g->lock = NULL;
    }
}
#else
typedef struct { mtx_t *lock; } ae_mutex;
typedef struct { mtx_t *lock; } ae_guard;
static inline ae_mutex ae_mutex_new(void) {
    mtx_t *lock = (mtx_t *)malloc(sizeof(mtx_t));
    if (!lock || mtx_init(lock, mtx_plain) != thrd_success) ae_trap("mutex_new failed");
    ae_mutex_register(lock);
    ae_mutex value = { lock };
    return value;
}
static inline ae_mutex ae_mutex_copy(ae_mutex m) { return m; }
static inline void ae_mutex_release(ae_mutex m) { (void)m; }
static inline ae_guard ae_mutex_lock(ae_mutex m) {
    mtx_lock(m.lock);
    ae_guard value = { m.lock };
    return value;
}
static inline void ae_mutex_unlock(ae_guard *g) {
    if (g->lock != NULL) {
        mtx_unlock(g->lock);
        g->lock = NULL;
    }
}
#endif
// unit: -
static inline ae_guard ae_guard_take(ae_guard *g) {
    ae_guard value = *g;
    g->lock = NULL;
    return value;
}

// Channels (spec/concurrency.md §10): copy-semantics handle to a
// process-lifetime bounded or rendezvous (cap == 0) i64 channel. Blocking
// send/recv, draining after close, and blocked senders woken with false.
// unit: ae_chan ae_chan_state
#ifdef _WIN32
struct _RTL_SRWLOCK;
struct _RTL_CONDITION_VARIABLE;
extern void InitializeSRWLock(struct _RTL_SRWLOCK *lock);
extern void AcquireSRWLockExclusive(struct _RTL_SRWLOCK *lock);
extern void ReleaseSRWLockExclusive(struct _RTL_SRWLOCK *lock);
extern void InitializeConditionVariable(struct _RTL_CONDITION_VARIABLE *cv);
extern int SleepConditionVariableSRW(struct _RTL_CONDITION_VARIABLE *cv, struct _RTL_SRWLOCK *lock, unsigned long ms, unsigned long flags);
extern void WakeConditionVariable(struct _RTL_CONDITION_VARIABLE *cv);
extern void WakeAllConditionVariable(struct _RTL_CONDITION_VARIABLE *cv);
extern void Sleep(unsigned long ms);
#else
#include <pthread.h>
#endif
typedef struct {
#ifdef _WIN32
    void *lock_storage;
    void *not_full_storage;
    void *not_empty_storage;
#else
    pthread_mutex_t lock;
    pthread_cond_t not_full;
    pthread_cond_t not_empty;
#endif
    int64_t *buf;
    int64_t cap;
    int64_t head;
    int64_t count;
    int64_t slot;
    int has_slot;
    int closed;
} ae_chan_state;
typedef struct { ae_chan_state *state; } ae_chan;
#ifdef _WIN32
static void *ae_select_lock_storage AE_LOCK_UNUSED = NULL;
static void *ae_select_cv_storage AE_LOCK_UNUSED = NULL;
#else
static pthread_mutex_t ae_select_lock AE_LOCK_UNUSED = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t ae_select_cv AE_LOCK_UNUSED = PTHREAD_COND_INITIALIZER;
#endif
static _Atomic unsigned long long ae_select_generation AE_LOCK_UNUSED = 0;
static _Atomic int ae_select_initialized AE_LOCK_UNUSED = 0;
static void ae_select_initialize(void) {
    int expected = 0;
    if (!atomic_compare_exchange_strong_explicit(
            &ae_select_initialized, &expected, 1, memory_order_acq_rel, memory_order_acquire)) {
        while (atomic_load_explicit(&ae_select_initialized, memory_order_acquire) != 2) {}
        return;
    }
#ifdef _WIN32
    InitializeSRWLock((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
    InitializeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&ae_select_cv_storage);
#endif
    atomic_store_explicit(&ae_select_initialized, 2, memory_order_release);
}
static void ae_chan_select_wake_all(void) {
    ae_select_initialize();
#ifdef _WIN32
    AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
    atomic_fetch_add_explicit(&ae_select_generation, 1u, memory_order_release);
    WakeAllConditionVariable((struct _RTL_CONDITION_VARIABLE *)&ae_select_cv_storage);
    ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
#else
    pthread_mutex_lock(&ae_select_lock);
    atomic_fetch_add_explicit(&ae_select_generation, 1u, memory_order_release);
    pthread_cond_broadcast(&ae_select_cv);
    pthread_mutex_unlock(&ae_select_lock);
#endif
}
// unit: -
static inline ae_chan ae_chan_new(int64_t cap) {
    if (cap < 0) ae_trap("chan_new capacity must be non-negative");
    ae_chan_state *s = (ae_chan_state *)calloc(1, sizeof(ae_chan_state));
    if (!s) ae_trap("out of memory");
    s->cap = cap;
    if (cap > 0) {
        s->buf = (int64_t *)calloc((size_t)cap, sizeof(int64_t));
        if (!s->buf) ae_trap("out of memory");
    }
#ifdef _WIN32
    InitializeSRWLock((struct _RTL_SRWLOCK *)&s->lock_storage);
    InitializeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&s->not_full_storage);
    InitializeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&s->not_empty_storage);
#else
    pthread_mutex_init(&s->lock, NULL);
    pthread_cond_init(&s->not_full, NULL);
    pthread_cond_init(&s->not_empty, NULL);
#endif
    ae_chan value = { s };
    return value;
}
#ifdef _WIN32
#define _AE_CHAN_LOCK(s) AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&(s)->lock_storage)
#define _AE_CHAN_UNLOCK(s) ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&(s)->lock_storage)
#define _AE_CHAN_WAIT(cv, s) SleepConditionVariableSRW((struct _RTL_CONDITION_VARIABLE *)&(s)->cv##_storage, (struct _RTL_SRWLOCK *)&(s)->lock_storage, 0xFFFFFFFFu, 0)
#define _AE_CHAN_WAKE(cv, s) WakeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&(s)->cv##_storage)
#define _AE_CHAN_WAKE_ALL(cv, s) WakeAllConditionVariable((struct _RTL_CONDITION_VARIABLE *)&(s)->cv##_storage)
#else
#define _AE_CHAN_LOCK(s) pthread_mutex_lock(&(s)->lock)
#define _AE_CHAN_UNLOCK(s) pthread_mutex_unlock(&(s)->lock)
#define _AE_CHAN_WAIT(cv, s) pthread_cond_wait(&(s)->cv, &(s)->lock)
#define _AE_CHAN_WAKE(cv, s) pthread_cond_signal(&(s)->cv)
#define _AE_CHAN_WAKE_ALL(cv, s) pthread_cond_broadcast(&(s)->cv)
#endif
static inline bool ae_chan_send(ae_chan ch, int64_t value) {
    ae_chan_state *s = ch.state;
    _AE_CHAN_LOCK(s);
    bool ok = false;
    if (s->cap == 0) {
        while (!s->closed && s->has_slot) _AE_CHAN_WAIT(not_full, s);
        if (!s->closed) {
            s->slot = value;
            s->has_slot = 1;
            _AE_CHAN_WAKE(not_empty, s);
            ae_chan_select_wake_all();
            while (!s->closed && s->has_slot) _AE_CHAN_WAIT(not_full, s);
            if (!s->has_slot) {
                ok = true;
            } else {
                s->has_slot = 0;
                ok = false;
            }
        }
    } else {
        while (!s->closed && s->count == s->cap) _AE_CHAN_WAIT(not_full, s);
        if (!s->closed) {
            const int64_t tail = (s->head + s->count) % s->cap;
            s->buf[tail] = value;
            s->count += 1;
            ok = true;
            _AE_CHAN_WAKE(not_empty, s);
            ae_chan_select_wake_all();
        }
    }
    _AE_CHAN_UNLOCK(s);
    return ok;
}
static inline int64_t ae_chan_recv(ae_chan ch) {
    ae_chan_state *s = ch.state;
    _AE_CHAN_LOCK(s);
    int64_t value = 0;
    if (s->cap == 0) {
        while (!s->closed && !s->has_slot) _AE_CHAN_WAIT(not_empty, s);
        if (s->has_slot) {
            value = s->slot;
            s->has_slot = 0;
            _AE_CHAN_WAKE_ALL(not_full, s);
        }
    } else {
        while (!s->closed && s->count == 0) _AE_CHAN_WAIT(not_empty, s);
        if (s->count > 0) {
            value = s->buf[s->head];
            s->head = (s->head + 1) % s->cap;
            s->count -= 1;
            _AE_CHAN_WAKE(not_full, s);
        }
    }
    _AE_CHAN_UNLOCK(s);
    return value;
}
static inline void ae_chan_close(ae_chan ch) {
    ae_chan_state *s = ch.state;
    _AE_CHAN_LOCK(s);
    s->closed = 1;
    _AE_CHAN_WAKE_ALL(not_full, s);
    _AE_CHAN_WAKE_ALL(not_empty, s);
    ae_chan_select_wake_all();
    _AE_CHAN_UNLOCK(s);
}
static inline bool ae_chan_try_send(ae_chan ch, int64_t value) {
    ae_chan_state *s = ch.state;
    _AE_CHAN_LOCK(s);
    bool ok = false;
    if (!s->closed && s->cap > 0 && s->count < s->cap) {
        const int64_t tail = (s->head + s->count) % s->cap;
        s->buf[tail] = value;
        s->count += 1;
        ok = true;
        _AE_CHAN_WAKE(not_empty, s);
        ae_chan_select_wake_all();
    }
    _AE_CHAN_UNLOCK(s);
    return ok;
}
static inline bool ae_chan_is_ready(ae_chan ch) {
    ae_chan_state *s = ch.state;
    _AE_CHAN_LOCK(s);
    const bool ready = s->closed || (s->cap == 0 ? s->has_slot != 0 : s->count > 0);
    _AE_CHAN_UNLOCK(s);
    return ready;
}
static inline bool ae_chan_is_closed(ae_chan ch) {
    ae_chan_state *s = ch.state;
    _AE_CHAN_LOCK(s);
    const bool closed = s->closed != 0;
    _AE_CHAN_UNLOCK(s);
    return closed;
}
static inline int64_t ae_chan_select(ae_chan ch1, ae_chan ch2) {
    ae_select_initialize();
    for (;;) {
#ifdef _WIN32
        AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
        unsigned long long generation = atomic_load_explicit(&ae_select_generation, memory_order_acquire);
        ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
#else
        pthread_mutex_lock(&ae_select_lock);
        unsigned long long generation = atomic_load_explicit(&ae_select_generation, memory_order_acquire);
        pthread_mutex_unlock(&ae_select_lock);
#endif
        if (ae_chan_is_closed(ch1)) return 0;
        if (ae_chan_is_closed(ch2)) return 1;
        if (ae_chan_is_ready(ch1)) return 0;
        if (ae_chan_is_ready(ch2)) return 1;
#ifdef _WIN32
        AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
        while (atomic_load_explicit(&ae_select_generation, memory_order_acquire) == generation) {
            (void)SleepConditionVariableSRW(
                (struct _RTL_CONDITION_VARIABLE *)&ae_select_cv_storage,
                (struct _RTL_SRWLOCK *)&ae_select_lock_storage,
                0xFFFFFFFFu, 0);
        }
        ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
#else
        pthread_mutex_lock(&ae_select_lock);
        while (atomic_load_explicit(&ae_select_generation, memory_order_acquire) == generation) {
            pthread_cond_wait(&ae_select_cv, &ae_select_lock);
        }
        pthread_mutex_unlock(&ae_select_lock);
#endif
    }
}

// Task scopes: an executor whose release drains every spawned child, so an
// early return still joins the work it started.
typedef struct { void *state; } ae_task_scope;
static inline ae_task_scope ae_scope_new(void) {
    ae_exec ex = ae_exec_new();
    ae_task_scope scope = { ex.state };
    return scope;
}
static inline void ae_scope_spawn(ae_task_scope sc, ae_task_entry_fn entry, void *ctx) {
    ae_exec ex = { sc.state };
    ae_task_spawn(ex, entry, ctx);
}
static inline void ae_scope_release(ae_task_scope *sc) {
    if (sc->state) {
        ae_exec ex = { sc->state };
        (void)ae_exec_run(ex);
        sc->state = NULL;
    }
}
static inline ae_task_scope ae_task_scope_take(ae_task_scope *sc) {
    ae_task_scope value = *sc;
    sc->state = NULL;
    return value;
}

// Multi-worker work-stealing pool: spawn enqueues a task, join starts the
// workers (up to 16), lets them drain and steal, then returns the completed
// count. The pool handle itself is process-lifetime.
// unit: ae_pool ae_pool_new ae_pool_spawn ae_pool_join
typedef struct ae_pool_task {
    ae_task_entry_fn entry;
    void *ctx;
    struct ae_pool_task *next;
} ae_pool_task;
typedef struct {
    atomic_flag lock;
    ae_pool_task *head;
    ae_pool_task *tail;
} ae_pool_queue;
typedef struct {
    int64_t workers;
    int64_t next_q;
    _Atomic int64_t completed;
    ae_pool_queue queues[16];
} ae_pool_state;
typedef struct { ae_pool_state *state; } ae_pool;
typedef struct {
    ae_pool_state *pool;
    int64_t id;
} ae_pool_worker_arg;
// unit: -
static inline void ae_pool_lock(atomic_flag *flag) {
    while (atomic_flag_test_and_set_explicit(flag, memory_order_acquire)) {}
}
static inline void ae_pool_unlock(atomic_flag *flag) {
    atomic_flag_clear_explicit(flag, memory_order_release);
}
static inline ae_pool_task *ae_pool_pop_one(ae_pool_queue *q) {
    ae_pool_lock(&q->lock);
    ae_pool_task *task = q->head;
    if (task) {
        q->head = task->next;
        if (!q->head) q->tail = NULL;
        task->next = NULL;
    }
    ae_pool_unlock(&q->lock);
    return task;
}
static void ae_pool_worker_run(void *param) {
    ae_pool_worker_arg *arg = (ae_pool_worker_arg *)param;
    ae_pool_state *p = arg->pool;
    const int64_t me = arg->id;
    for (;;) {
        ae_pool_task *task = ae_pool_pop_one(&p->queues[me]);
        if (!task) {
            for (int64_t off = 1; off < p->workers; off++) {
                const int64_t victim = (me + off) % p->workers;
                task = ae_pool_pop_one(&p->queues[victim]);
                if (task) break;
            }
        }
        if (!task) break;
        task->entry(task->ctx);
        free(task->ctx);
        free(task);
        atomic_fetch_add(&p->completed, 1);
    }
}
static inline ae_pool ae_pool_new(int64_t workers) {
    if (workers < 1) workers = 1;
    if (workers > 16) workers = 16;
    ae_pool_state *p = (ae_pool_state *)calloc(1, sizeof(ae_pool_state));
    if (!p) ae_trap("out of memory");
    p->workers = workers;
    atomic_init(&p->completed, 0);
    ae_pool value = { p };
    return value;
}
static inline void ae_pool_spawn(ae_pool pool, ae_task_entry_fn entry, void *ctx) {
    ae_pool_state *p = pool.state;
    ae_pool_task *task = (ae_pool_task *)calloc(1, sizeof(ae_pool_task));
    if (!task) ae_trap("out of memory");
    task->entry = entry;
    task->ctx = ctx;
    const int64_t qid = p->next_q % p->workers;
    p->next_q += 1;
    ae_pool_queue *q = &p->queues[qid];
    ae_pool_lock(&q->lock);
    if (q->tail) {
        q->tail->next = task;
        q->tail = task;
    } else {
        q->head = q->tail = task;
    }
    ae_pool_unlock(&q->lock);
}
static inline int64_t ae_pool_join(ae_pool pool) {
    ae_pool_state *p = pool.state;
    atomic_store(&p->completed, 0);
    ae_thread_slot *handles[16];
    ae_pool_worker_arg args[16];
    for (int64_t i = 0; i < p->workers; i++) {
        args[i].pool = p;
        args[i].id = i;
        handles[i] = ae_thread_spawn_ctx(ae_pool_worker_run, &args[i]);
        if (!handles[i]) ae_trap("out of memory");
    }
    for (int64_t i = 0; i < p->workers; i++) {
        if (!ae_thread_join(handles[i]->native)) ae_trap("pool worker join failed");
        free(handles[i]);
    }
    return atomic_load(&p->completed);
}
