static inline void ae_print_i64(int64_t value) { printf("%" PRId64, value); fputc(10, stdout); }
static inline void ae_print_u64(uint64_t value) { printf("%" PRIu64, value); fputc(10, stdout); }
static inline void ae_print_bool(bool value) { fputs(value ? "true" : "false", stdout); fputc(10, stdout); }
static inline void ae_print_cstr(const char *text) { fputs(text, stdout); fputc(10, stdout); }

static inline size_t ae_utf8_encode(uint32_t cp, char out[4]) {
    if (cp <= 0x7Fu) {
        out[0] = (char)cp;
        return 1;
    } else if (cp <= 0x7FFu) {
        out[0] = (char)(0xC0u | (cp >> 6));
        out[1] = (char)(0x80u | (cp & 0x3Fu));
        return 2;
    } else if (cp <= 0xFFFFu) {
        out[0] = (char)(0xE0u | (cp >> 12));
        out[1] = (char)(0x80u | ((cp >> 6) & 0x3Fu));
        out[2] = (char)(0x80u | (cp & 0x3Fu));
        return 3;
    } else {
        out[0] = (char)(0xF0u | (cp >> 18));
        out[1] = (char)(0x80u | ((cp >> 12) & 0x3Fu));
        out[2] = (char)(0x80u | ((cp >> 6) & 0x3Fu));
        out[3] = (char)(0x80u | (cp & 0x3Fu));
        return 4;
    }
}
static inline void ae_print_char(uint32_t value) {
    char buffer[4];
    const size_t length = ae_utf8_encode(value, buffer);
    fwrite(buffer, 1, length, stdout);
    fputc(10, stdout);
}

static inline size_t ae_f64_fixed(double value, char *out, size_t cap) {
    for (int decimals = 0; decimals <= 17; decimals++) {
        const int written = snprintf(out, cap, "%.*f", decimals, value);
        if (written < 0 || (size_t)written >= cap) return 0;
        if (strtod(out, NULL) != value) continue;
        size_t length = (size_t)written;
        char *dot = memchr(out, '.', length);
        if (dot) {
            char *end = out + length;
            while (end > dot + 2 && end[-1] == '0') end -= 1;
            length = (size_t)(end - out);
        }
        return length;
    }
    return 0;
}
static inline size_t ae_f64_scientific(double value, char *out, size_t cap) {
    for (int digits = 1; digits <= 17; digits++) {
        const int written = snprintf(out, cap, "%.*e", digits - 1, value);
        if (written < 0 || (size_t)written >= cap) return 0;
        if (strtod(out, NULL) == value) return (size_t)written;
    }
    return 0;
}
static inline size_t ae_f64_exponent_form(char *text, size_t length) {
    char *marker = memchr(text, 'e', length);
    if (!marker) marker = memchr(text, 'E', length);
    if (!marker) return length;
    const size_t mantissa = (size_t)(marker - text);
    char sign = '+';
    size_t at = mantissa + 1;
    if (at < length && (text[at] == '+' || text[at] == '-')) { sign = text[at]; at += 1; }
    while (at < length && text[at] == '0') at += 1;
    size_t cursor = mantissa;
    text[cursor++] = 'e';
    text[cursor++] = sign;
    if (at == length) {
        text[cursor++] = '0';
    } else {
        while (at < length) text[cursor++] = text[at++];
    }
    return cursor;
}
static inline size_t ae_f64_text(double value, char *out, size_t cap) {
    if (isnan(value)) { memcpy(out, "nan", 3); return 3; }
    if (isinf(value)) {
        const char *text = value < 0.0 ? "-inf" : "inf";
        const size_t length = strlen(text);
        memcpy(out, text, length);
        return length;
    }
    char fixed[64];
    char scientific[64];
    const size_t fixed_length = (value > -1e17 && value < 1e17) ? ae_f64_fixed(value, fixed, sizeof fixed) : 0;
    const size_t scientific_length = ae_f64_scientific(value, scientific, sizeof scientific);
    char *chosen = fixed;
    size_t length = fixed_length;
    if (scientific_length > 0 && (fixed_length == 0 || scientific_length < fixed_length)) {
        chosen = scientific;
        length = scientific_length;
    }
    if (length == 0) { memcpy(out, "nan", 3); return 3; }
    length = ae_f64_exponent_form(chosen, length);
    const bool plain = !memchr(chosen, '.', length) && !memchr(chosen, 'e', length);
    memcpy(out, chosen, length);
    if (plain && length + 2 <= cap) {
        out[length++] = '.';
        out[length++] = '0';
    }
    return length;
}
static inline void ae_print_f64(double value) {
    char buffer[96];
    const size_t length = ae_f64_text(value, buffer, sizeof buffer);
    fwrite(buffer, 1, length, stdout);
    fputc(10, stdout);
}
_Noreturn static inline void ae_exit(int64_t code) { exit((int)code); }

// Float guards. The same rule as integer division: zero is a reported failure,
// never a silent infinity, and an integer-to-float conversion that would round
// is refused instead of approximated (the legacy runtime's contract).
static inline double ae_f64_div(double a, double b, size_t line, size_t column) {
    if (b == 0.0) ae_fail_at("f64 division by zero", line, column);
    return a / b;
}
static inline float ae_f32_div(float a, float b, size_t line, size_t column) {
    if (b == 0.0f) ae_fail_at("f32 division by zero", line, column);
    return a / b;
}
static inline double ae_f64_from_i64(int64_t value, size_t line, size_t column) {
    // Every integer up to 2^53 is exact; beyond that the conversion would
    // round silently, so it is refused.
    if (value > INT64_C(9007199254740992) || value < -INT64_C(9007199254740992)) {
        ae_fail_at("i64 to f64 conversion would lose precision", line, column);
    }
    return (double)value;
}
// B7: bit-preserving f64 <-> i64 transport for payloads that ride the i64
// runtime families (`Chan[f64]`, `Mutex[f64]`). memcpy moves the exact
// IEEE-754 bit pattern; a numeric cast would round and lose NaN payloads.
static inline int64_t ae_f64_bits(double value) {
    int64_t bits;
    memcpy(&bits, &value, sizeof bits);
    return bits;
}
static inline double ae_bits_f64(int64_t bits) {
    double value;
    memcpy(&value, &bits, sizeof value);
    return value;
}
static inline uint32_t ae_u32_to_char(uint32_t value, size_t line, size_t column) {
    // A char is a Unicode scalar value: surrogates and anything past U+10FFFF
    // are rejected rather than reinterpreted.
    if (value > 0x10FFFFu || (value >= 0xD800u && value <= 0xDFFFu)) {
        ae_fail_at("invalid Unicode scalar value", line, column);
    }
    return value;
}

// Extern bridge (ADR-0238 stage 3): the pure backend ships the small set of
// runtime symbols the language's `extern "C"` corpus links against, instead
// of depending on the main runtime's translation unit. A declaration naming
// a symbol outside this set still fails closed, so an unsupported extern is
// a compile-time diagnostic rather than a link error.
static inline int64_t ae_extern_probe(int64_t v) { return v * 2 + 1; }
// M7.1.04: the callback probe. The host passes a function pointer and a
// value; the callee invokes the callback once. Only non-capturing closures
// convert to `fn(..)`, so there is no environment to outlive the call.
static inline int64_t ae_callback_probe(int64_t (*callback)(int64_t), int64_t value) {
    return callback(value);
}
// M7.1.04: the callback registry. Register stores a non-capturing closure's
// function pointer, invoke calls it, unregister clears it. Only `fn(..)`
// values reach these functions, and only non-capturing closures convert to
// `fn(..)`, so the callee can never hold an environment past the call.
// unit: ae_callback_slot
static int64_t (*ae_callback_slot)(int64_t) = NULL;
// unit: -
static inline int64_t ae_callback_register(int64_t (*callback)(int64_t)) {
    ae_callback_slot = callback;
    return 0;
}
static inline int64_t ae_callback_invoke(int64_t value) {
    if (!ae_callback_slot) ae_fail_at("ae_callback_invoke called with no registered callback", 0, 0);
    return ae_callback_slot(value);
}
static inline int64_t ae_callback_unregister(void) {
    ae_callback_slot = NULL;
    return 0;
}
static inline int64_t ae_callback_registered(void) {
    return ae_callback_slot != NULL;
}
// M7.1.03: the ownership-annotation probes. `ae_borrowed_probe` only reads
// the host's buffer (the caller keeps ownership and releases it);
// `ae_owned_probe` takes ownership of an `ae_std_alloc` buffer and releases
// it, so the caller must not touch it afterwards.
static inline int64_t ae_borrowed_probe(int64_t *data, int64_t len) {
    int64_t total = 0;
    for (int64_t at = 0; at < len; at++) total += data[at];
    return total;
}
static inline int64_t ae_owned_probe(int64_t *data, int64_t len) {
    int64_t total = 0;
    for (int64_t at = 0; at < len; at++) total += data[at];
    free((void *)data);
    return total;
}
// M2.12 U7 exposure trampoline: a real C caller reaches the `#[no_mangle]`
// exposure through a foreign declaration of a symbol defined later in the
// same translation unit. `static inline` keeps it uninstantiated unless a
// program actually calls it, so the `test_add` reference ships with the
// programs that ask for it.
static inline int64_t ae_exposure_trampoline(int64_t a, int64_t b) {
    extern int64_t test_add(int64_t a, int64_t b);
    return test_add(a, b);
}
static inline int64_t *ae_std_alloc(int64_t size, int64_t line, int64_t column) {
    if (size < 0) ae_fail_at("out of memory", (size_t)line, (size_t)column);
    void *out = malloc((size_t)size + 1u);
    if (!out) ae_fail_at("out of memory", (size_t)line, (size_t)column);
    return (int64_t *)out;
}
static inline int64_t *ae_std_free(int64_t *block) {
    // The wrapper returns the block value so a call site can bind it (the
    // legacy bridge does the same); the address is not dereferenced again.
    const uintptr_t address = (uintptr_t)block;
    free(block);
    return (int64_t *)address;
}
// The language-visible Allocator surface honors its `align` argument (SA-5).
// The base pointer lives in a header immediately before the aligned block, so
// the matching free is portable: no `aligned_alloc`/`_aligned_free` platform
// split, and an aligned block is never passed to `ae_std_free`.
static inline int64_t *ae_std_alloc_aligned(int64_t size, int64_t align, int64_t line, int64_t column) {
    if (size < 0) ae_fail_at("out of memory", (size_t)line, (size_t)column);
    size_t alignment = align < 1 ? 1u : (size_t)align;
    if (alignment < sizeof(void *)) alignment = sizeof(void *);
    size_t power = 1u;
    while (power < alignment) {
        if (power > (SIZE_MAX >> 1u)) ae_fail_at("invalid alignment", (size_t)line, (size_t)column);
        power <<= 1u;
    }
    alignment = power;
    if ((uint64_t)size > (uint64_t)SIZE_MAX - (uint64_t)alignment - sizeof(void *) - 1u) {
        ae_fail_at("out of memory", (size_t)line, (size_t)column);
    }
    size_t total = (size_t)size + 1u + alignment + sizeof(void *);
    void *base = malloc(total);
    if (!base) ae_fail_at("out of memory", (size_t)line, (size_t)column);
    uintptr_t raw = (uintptr_t)base + sizeof(void *);
    uintptr_t aligned = (raw + (alignment - 1u)) & ~(uintptr_t)(alignment - 1u);
    ((void **)aligned)[-1] = base;
    return (int64_t *)aligned;
}
static inline int64_t *ae_std_free_aligned(int64_t *block) {
    const uintptr_t address = (uintptr_t)block;
    if (block) free(((void **)block)[-1]);
    return (int64_t *)address;
}
