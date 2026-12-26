//! Property-based regression tests derived from historical bug classes
//! (string concat/aliasing, UTF-8 boundary slicing, map tombstone/rehash
//! equivalence, and integer overflow/div-zero invariants).

use std::collections::BTreeMap;
use std::process::Command;

const CORE_C: &str = concat!(
    include_str!("../src/runtime/rt_core.c"),
    include_str!("../src/runtime/rt_io.c"),
    include_str!("../src/runtime/rt_net.c"),
    include_str!("../src/runtime/rt_proc.c"),
    include_str!("../src/runtime/rt_sync.c"),
);

/// Compile and run a small C11 harness linked directly against `core.c`'s
/// string and map runtime primitives.
fn compile_and_run_c(harness_c: &str, name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("ae-prop-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let src_path = dir.join("harness.c");
    let exe_path = dir.join(if cfg!(windows) { "harness.exe" } else { "harness" });

    // Extract only the self-contained ae_str, ae_vec, and ae_map sections from core.c
    // so the property harness has zero OS/FS header dependencies.
    let str_end = CORE_C
        .find("static inline size_t ae_u64_to_buf")
        .expect("core.c should contain ae_u64_to_buf");
    let str_slice = &CORE_C[..str_end];

    let vec_start = CORE_C
        .find("typedef struct {\n    void *data;")
        .or_else(|| CORE_C.find("typedef struct {\r\n    void *data;"))
        .expect("core.c should contain ae_vec struct");
    let vec_end = CORE_C[vec_start..]
        .find("static inline void ae_vec_sort_i64")
        .map(|i| vec_start + i)
        .expect("core.c should contain ae_vec_sort_i64");
    let vec_slice = &CORE_C[vec_start..vec_end];

    let map_start = CORE_C
        .find("typedef struct { ae_str key; int64_t value; } ae_map_slot;")
        .expect("core.c should contain ae_map_slot");
    let map_end = CORE_C[map_start..]
        .find("static inline ae_map ae_map_take(ae_map *m)")
        .map(|i| map_start + i)
        .expect("core.c should contain ae_map_take");
    let map_slice = &CORE_C[map_start..map_end];

    let full_c = format!(
        r#"#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdatomic.h>
#include <limits.h>
#include <setjmp.h>
#include <math.h>

static jmp_buf prop_trap_jmp;
static int prop_trap_armed = 0;
static const char *prop_last_trap = NULL;

static void ae_trap(const char *msg) {{
    prop_last_trap = msg;
    if (prop_trap_armed) {{
        longjmp(prop_trap_jmp, 1);
    }}
    fprintf(stderr, "UNEXPECTED TRAP: %s\n", msg);
    exit(99);
}}
static void ae_fail_at(const char *msg, size_t line, size_t col) {{
    (void)line; (void)col;
    ae_trap(msg);
}}

{str_slice}
{vec_slice}
{map_slice}

{harness_c}
"#
    );

    std::fs::write(&src_path, full_c).expect("write harness.c");
    let cc = std::env::var("AE_CC").unwrap_or_else(|_| "gcc".to_string());
    let status = Command::new(&cc)
        .args(["-std=c11", "-O2", "-Wall", "-Wno-unused-function"])
        .arg(&src_path)
        .arg("-o")
        .arg(&exe_path)
        .status()
        .expect("invoke C compiler");
    assert!(status.success(), "C compiler failed for {name}");

    let out = Command::new(&exe_path).output().expect("run harness");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "property harness {name} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8 stdout")
}

#[test]
fn property_string_concat_capacity_and_self_aliasing() {
    // Tests 200 randomized sequences of appends, empty appends, self-concat,
    // and view-of-self concat against an independent reference buffer.
    let harness = r#"
static uint64_t rng_state = 0x9e3779b97f4a7c15ULL;
static uint64_t next_u64(void) {
    uint64_t x = rng_state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    rng_state = x;
    return x * 0x2545F4914F6CDD1DULL;
}

int main(void) {
    char ref[65536];
    for (int trial = 0; trial < 200; trial++) {
        ae_str s = ae_str_from_parts("", 0, false);
        size_t ref_len = 0;
        ref[0] = 0;
        int steps = 10 + (int)(next_u64() % 60);
        for (int step = 0; step < steps; step++) {
            uint64_t op = next_u64() % 5;
            if (op == 0) {
                // Append empty literal
                s = ae_str_concat(s, ae_str_from_parts("", 0, false));
            } else if (op == 1 || op == 2) {
                // Append random 1..15 ASCII bytes
                char chunk[16];
                size_t n = 1 + (size_t)(next_u64() % 15);
                if (ref_len + n >= sizeof(ref) - 1) continue;
                for (size_t i = 0; i < n; i++) chunk[i] = (char)('a' + (next_u64() % 26));
                chunk[n] = 0;
                memcpy(ref + ref_len, chunk, n);
                ref_len += n;
                ref[ref_len] = 0;
                ae_str rhs = (op == 1)
                    ? ae_str_from_parts(chunk, (int64_t)n, false)
                    : ae_str_alloc_copy(chunk, (int64_t)n);
                s = ae_str_concat(s, rhs);
            } else if (op == 3 && ref_len > 0 && ref_len * 2 < sizeof(ref) - 1) {
                // Self-aliasing view concat: s = s + view(s[start..end])
                size_t a = (size_t)(next_u64() % ref_len);
                size_t b = a + (size_t)(next_u64() % (ref_len - a + 1));
                size_t n = b - a;
                memmove(ref + ref_len, ref + a, n);
                ref_len += n;
                ref[ref_len] = 0;
                ae_str view = ae_str_from_parts(s.ptr + a, (int64_t)n, false);
                s = ae_str_concat(s, view);
            } else if (op == 4 && ref_len > 0 && ref_len * 2 < sizeof(ref) - 1) {
                // Full self-concat via view
                memmove(ref + ref_len, ref, ref_len);
                ref_len *= 2;
                ref[ref_len] = 0;
                ae_str view = ae_str_view(s);
                s = ae_str_concat(s, view);
            }
            if (s.len != (int64_t)ref_len) {
                fprintf(stderr, "len mismatch trial=%d step=%d got=%lld exp=%zu\n",
                        trial, step, (long long)s.len, ref_len);
                return 1;
            }
            if (s.owned && s.cap < s.len) {
                fprintf(stderr, "cap invariant violated: cap=%lld < len=%lld\n",
                        (long long)s.cap, (long long)s.len);
                return 2;
            }
            if (ref_len > 0 && memcmp(s.ptr, ref, ref_len) != 0) {
                fprintf(stderr, "content mismatch trial=%d step=%d\n", trial, step);
                return 3;
            }
            if (s.ptr && s.ptr[s.len] != 0) {
                fprintf(stderr, "NUL terminator missing\n");
                return 4;
            }
        }
        ae_str_release(&s);
    }
    printf("OK 200 trials\n");
    return 0;
}
"#;
    let out = compile_and_run_c(harness, "str_concat");
    assert!(out.contains("OK 200 trials"));
}

#[test]
fn property_utf8_slice_boundary_invariants() {
    // Exhaustively tests every (start, end) pair on a multi-byte UTF-8 string
    // containing 1-, 2-, 3-, and 4-byte UTF-8 sequences.
    let harness = r#"
int main(void) {
    // "A" (1B) + "\xC3\xA9" (2B, e-acute) + "\xE4\xB8\xAD" (3B, 中) + "\xF0\x9F\x98\x80" (4B, 😀)
    const char *raw = "A\xC3\xA9\xE4\xB8\xAD\xF0\x9F\x98\x80";
    const int64_t n = 10;
    const bool valid_boundary[11] = {
        true,  // 0
        true,  // 1 (after 'A')
        false, // 2 (inside 2B)
        true,  // 3 (after 2B)
        false, // 4 (inside 3B)
        false, // 5 (inside 3B)
        true,  // 6 (after 3B)
        false, // 7 (inside 4B)
        false, // 8 (inside 4B)
        false, // 9 (inside 4B)
        true   // 10 (end)
    };
    ae_str s = ae_str_from_parts(raw, n, false);
    for (int64_t start = -1; start <= n + 1; start++) {
        for (int64_t end = -1; end <= n + 1; end++) {
            bool expect_ok = (start >= 0 && end >= start && end <= n
                              && valid_boundary[start] && valid_boundary[end]);
            prop_trap_armed = 1;
            if (setjmp(prop_trap_jmp) == 0) {
                ae_str sub = ae_str_slice(s, start, end, 1, 1);
                prop_trap_armed = 0;
                if (!expect_ok) {
                    fprintf(stderr, "expected trap for [%lld, %lld)\n", (long long)start, (long long)end);
                    return 1;
                }
                if (sub.len != end - start || (sub.len > 0 && memcmp(sub.ptr, raw + start, (size_t)sub.len) != 0)) {
                    fprintf(stderr, "slice mismatch for [%lld, %lld)\n", (long long)start, (long long)end);
                    return 2;
                }
                ae_str_release(&sub);
            } else {
                prop_trap_armed = 0;
                if (expect_ok) {
                    fprintf(stderr, "unexpected trap '%s' for [%lld, %lld)\n",
                            prop_last_trap ? prop_last_trap : "", (long long)start, (long long)end);
                    return 3;
                }
            }
        }
    }
    printf("OK utf8 exhaustive\n");
    return 0;
}
"#;
    let out = compile_and_run_c(harness, "utf8_slice");
    assert!(out.contains("OK utf8 exhaustive"));
}

#[test]
fn property_map_model_equivalence_with_tombstones_and_rehash() {
    // Runs 2,000 randomized put/inc/remove/lookup operations in C and verifies
    // the final sorted key-value dump matches an independent Rust BTreeMap model.
    let mut rng: u64 = 0x1234_5678_9abc_def0;
    let mut next = || {
        rng ^= rng >> 12;
        rng ^= rng << 25;
        rng ^= rng >> 27;
        rng.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };

    let mut model: BTreeMap<String, i64> = BTreeMap::new();
    let mut ops_c = String::new();
    for _ in 0..2000 {
        let key_id = next() % 120;
        let key = format!("k_{key_id}");
        let op = next() % 4;
        let val = (next() % 1000) as i64 - 500;
        match op {
            0 => {
                model.insert(key.clone(), val);
                ops_c.push_str(&format!(
                    "ae_map_put(&m, ae_str_from_parts(\"{key}\", {}, false), {val});\n",
                    key.len()
                ));
            }
            1 => {
                *model.entry(key.clone()).or_insert(0) += val;
                ops_c.push_str(&format!(
                    "ae_map_inc(&m, ae_str_from_parts(\"{key}\", {}, false), {val});\n",
                    key.len()
                ));
            }
            2 => {
                let existed = model.remove(&key).is_some();
                ops_c.push_str(&format!(
                    "if (ae_map_remove(&m, ae_str_from_parts(\"{key}\", {}, false)) != {}) return 10;\n",
                    key.len(),
                    if existed { "true" } else { "false" }
                ));
            }
            _ => {
                let expected = model.get(&key).copied();
                if let Some(exp) = expected {
                    ops_c.push_str(&format!(
                        "{{ int64_t v = 0; if (!ae_map_lookup(&m, ae_str_from_parts(\"{key}\", {}, false), &v) || v != {exp}) return 11; }}\n",
                        key.len()
                    ));
                } else {
                    ops_c.push_str(&format!(
                        "if (ae_map_has(&m, ae_str_from_parts(\"{key}\", {}, false))) return 12;\n",
                        key.len()
                    ));
                }
            }
        }
    }

    let harness = format!(
        r#"
int main(void) {{
    ae_map m = ae_map_new();
    {ops_c}
    ae_vec ks = ae_map_keys(&m);
    if (ks.len != m.len) return 20;
    for (int64_t i = 0; i < ks.len; i++) {{
        ae_str k = ((ae_str *)ks.data)[i];
        int64_t v = 0;
        if (!ae_map_lookup(&m, k, &v)) return 21;
        printf("%.*s=%lld\n", (int)k.len, k.ptr, (long long)v);
    }}
    ae_vec_release(&ks);
    ae_map_release(&m);
    return 0;
}}
"#
    );

    let out = compile_and_run_c(&harness, "map_model").replace("\r\n", "\n");
    let expected: String = model
        .iter()
        .map(|(k, v)| format!("{k}={v}\n"))
        .collect();
    assert_eq!(out, expected, "ae_map diverged from BTreeMap model");
}

#[test]
fn property_int_abs_and_minmax_boundary_invariants() {
    let harness = r#"
static uint64_t rng_state = 0x517cc1b727220a95ULL;
static uint64_t next_u64(void) {
    uint64_t x = rng_state;
    x ^= x >> 12; x ^= x << 25; x ^= x >> 27;
    rng_state = x;
    return x * 0x2545F4914F6CDD1DULL;
}

int main(void) {
    // INT64_MIN must trap on ae_int_abs
    prop_trap_armed = 1;
    if (setjmp(prop_trap_jmp) == 0) {
        (void)ae_int_abs(INT64_MIN, 1, 1);
        prop_trap_armed = 0;
        fprintf(stderr, "ae_int_abs(INT64_MIN) failed to trap\n");
        return 1;
    }
    prop_trap_armed = 0;

    // Boundary & random checks
    int64_t edges[] = { INT64_MIN + 1, -1000, -1, 0, 1, 1000, INT64_MAX };
    for (size_t i = 0; i < sizeof(edges) / sizeof(edges[0]); i++) {
        int64_t v = edges[i];
        int64_t a = ae_int_abs(v, 1, 1);
        if (a < 0) return 2;
        if (v >= 0 && a != v) return 3;
        if (v < 0 && a != -v) return 4;
    }

    for (int i = 0; i < 1000; i++) {
        int64_t a = (int64_t)next_u64();
        int64_t b = (int64_t)next_u64();
        if (ae_int_min(a, b) != ae_int_min(b, a)) return 5;
        if (ae_int_max(a, b) != ae_int_max(b, a)) return 6;
        if (ae_int_min(a, b) > ae_int_max(a, b)) return 7;
    }
    printf("OK int_abs_minmax\n");
    return 0;
}
"#;
    let out = compile_and_run_c(harness, "int_abs_minmax");
    assert!(out.contains("OK int_abs_minmax"));
}

#[test]
fn property_vec_model_equivalence_and_oob_traps() {
    let harness = r#"
static uint64_t rng_state = 0xfeedfacecafebeefULL;
static uint64_t next_u64(void) {
    uint64_t x = rng_state;
    x ^= x >> 12; x ^= x << 25; x ^= x >> 27;
    rng_state = x;
    return x * 0x2545F4914F6CDD1DULL;
}

int main(void) {
    ae_vec v = ae_vec_new((int64_t)sizeof(int64_t), NULL);
    int64_t ref[1024];
    int64_t ref_len = 0;

    for (int step = 0; step < 1000; step++) {
        uint64_t op = next_u64() % 4;
        if (op == 0 && ref_len < 1024) {
            int64_t val = (int64_t)next_u64();
            ae_vec_push(&v, &val);
            ref[ref_len++] = val;
        } else if (op == 1 && ref_len > 0) {
            int64_t idx = (int64_t)(next_u64() % (uint64_t)ref_len);
            int64_t val = (int64_t)next_u64();
            ae_vec_store(&v, idx, &val, 1, 1);
            ref[idx] = val;
        } else if (op == 2 && ref_len > 1) {
            int64_t i = (int64_t)(next_u64() % (uint64_t)ref_len);
            int64_t j = (int64_t)(next_u64() % (uint64_t)ref_len);
            ae_vec_swap(&v, i, j, 1, 1);
            int64_t tmp = ref[i]; ref[i] = ref[j]; ref[j] = tmp;
        } else if (ref_len > 0) {
            int64_t idx = (int64_t)(next_u64() % (uint64_t)ref_len);
            int64_t got = *(const int64_t *)ae_vec_at(&v, idx, 1, 1);
            if (got != ref[idx]) return 10;
        }
        if (v.len != ref_len || v.cap < v.len) return 11;
    }

    // Verify OOB traps at -1 and v.len
    int64_t bad_indices[2] = { -1, v.len };
    for (int k = 0; k < 2; k++) {
        prop_trap_armed = 1;
        if (setjmp(prop_trap_jmp) == 0) {
            (void)ae_vec_at(&v, bad_indices[k], 1, 1);
            prop_trap_armed = 0;
            return 12;
        }
        prop_trap_armed = 0;
    }

    ae_vec_release(&v);
    printf("OK vec_model\n");
    return 0;
}
"#;
    let out = compile_and_run_c(harness, "vec_model");
    assert!(out.contains("OK vec_model"));
}
