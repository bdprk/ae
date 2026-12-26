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
