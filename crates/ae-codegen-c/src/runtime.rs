//! Portable C11 runtime preamble and checked integer arithmetic helpers.

#[path = "runtime/prune.rs"]
mod prune;

use std::fmt::Write as _;

use ae_ty::IntTy;

use crate::types::int_c_bounds;

/// Emits standard C11 headers, `ae_unit_t`, `ae_trap`, and reachable runtime helpers.
pub(crate) fn emit_preamble(out: &mut String, program: &str) {
    out.push_str(
        "#if !defined(_WIN32) && !defined(_GNU_SOURCE)\n\
         #define _GNU_SOURCE\n\
         #endif\n\
         #if !defined(_WIN32) && !defined(_XOPEN_SOURCE)\n\
         #define _XOPEN_SOURCE 700\n\
         #endif\n\
         #if !defined(_WIN32) && !defined(_DEFAULT_SOURCE)\n\
         #define _DEFAULT_SOURCE\n\
         #endif\n\
         #include <inttypes.h>\n\
         #include <limits.h>\n\
         #include <math.h>\n\
         #include <stdbool.h>\n\
         #include <stddef.h>\n\
         #include <stdint.h>\n\
         #include <stdatomic.h>\n\
         #include <errno.h>\n\
         #include <stdio.h>\n\
         #include <stdlib.h>\n\
         #include <string.h>\n\
         #include <sys/stat.h>\n\
         #include <fcntl.h>\n\
         #ifndef _WIN32\n\
         #include <signal.h>\n\
         #include <sys/wait.h>\n\
         #include <threads.h>\n\
         #include <unistd.h>\n\
         #endif\n\
         #include <time.h>\n\n\
         // The pure runtime is one `static inline` block compiled into the
         // program's own translation unit, so GCC's interprocedural analyzers
         // see constants the legacy runtime hid behind its allocator's
         // indirect call (ae_os_alloc through a function pointer). Three of
         // them fire on deliberate patterns instead of bugs, and their text
         // would pollute the program's stderr, which snapshots compare
         // byte-for-byte: the i64-max OOM probe through ae_std_alloc reads as
         // an over-large malloc, a release of an unowned slot folds to a
         // no-op but keeps the free in a dead branch, and the alloc helpers
         // write a terminator after a zero-length region. Suppress exactly
         // these three; everything else still warns.
         #pragma GCC diagnostic ignored \"-Walloc-size-larger-than=\"\n\
         #pragma GCC diagnostic ignored \"-Wfree-nonheap-object\"\n\
         #pragma GCC diagnostic ignored \"-Wstringop-overflow=\"\n\n\
         typedef struct { uint8_t _unused; } ae_unit_t;\n\n\
         // The positioned failure sink is defined with the concurrency runtime\n\
         // (a child thread records a failure instead of ending the process).\n\
         static _Noreturn void ae_fail_at(const char *msg, size_t line, size_t column);\n\
         _Noreturn static inline void ae_trap(const char *msg) {\n\
             ae_fail_at(msg, 0, 0);\n\
         }\n\n",
    );

    // GCC and Clang lower `__builtin_*_overflow` to the hardware overflow
    // flag (a `jo` right after the operation on x86-64). The checked
    // arithmetic helpers below use it when it exists; the portable
    // pre-check stays as the fallback for every other C compiler.
    out.push_str(
        "#if defined(__GNUC__) || defined(__clang__)\n\
         #define AE_BUILTIN_OVERFLOW 1\n\
         #endif\n\n",
    );

    static RUNTIME_INDEX: std::sync::OnceLock<prune::RuntimeIndex> = std::sync::OnceLock::new();
    let index = RUNTIME_INDEX.get_or_init(|| {
        let mut runtime_src = String::with_capacity(240 * 1024);

        // The base runtime: printers, process exit, the allocator bridge (including
        // the aligned pair) and UTF-8 encoding. It lives in C data so this Rust
        // file stays a composer, not a 4,000-line string literal.
        runtime_src.push_str(include_str!("runtime/base.c"));

        // The modular C11 runtime: core strings/alloc, OS I/O, networking/TLS,
        // process/terminal/containers, and concurrency primitives.
        runtime_src.push_str(include_str!("runtime/rt_core.c"));
        runtime_src.push_str(include_str!("runtime/rt_io.c"));
        runtime_src.push_str(include_str!("runtime/rt_net.c"));
        runtime_src.push_str(include_str!("runtime/rt_proc.c"));
        runtime_src.push_str(include_str!("runtime/rt_sync.c"));

        let int_tys = [
            IntTy::I8,
            IntTy::I16,
            IntTy::I32,
            IntTy::I64,
            IntTy::Isize,
            IntTy::U8,
            IntTy::U16,
            IntTy::U32,
            IntTy::U64,
            IntTy::Usize,
        ];

        for ity in int_tys {
            emit_int_helpers(&mut runtime_src, ity);
            emit_int_method_helpers(&mut runtime_src, ity);
            emit_float_cast_helper(&mut runtime_src, ity);
        }

        prune::RuntimeIndex::build(&runtime_src)
    });

    out.push_str(&index.prune(program));
}

/// A float-to-integer cast truncates toward zero; non-finite and out-of-range
/// values trap instead of wrapping (the legacy runtime's per-width contract).
fn emit_float_cast_helper(out: &mut String, ity: IntTy) {
    let t = ity.c_name();
    let n = ity.name();
    // The bounds are exact doubles: one past the representable range, so the
    // comparison never rounds. Unsigned targets clamp -0.5..0 to 0 through a
    // wider signed cast; u64/usize reject negatives outright.
    let (low, high, body) = match ity {
        IntTy::I8 => ("-129.0", "128.0", format!("return ({t})value;")),
        IntTy::U8 => ("-1.0", "256.0", format!("return ({t})(int16_t)value;")),
        IntTy::I16 => ("-32769.0", "32768.0", format!("return ({t})value;")),
        IntTy::U16 => ("-1.0", "65536.0", format!("return ({t})(int32_t)value;")),
        IntTy::I32 => ("-2147483649.0", "2147483648.0", format!("return ({t})value;")),
        IntTy::U32 => ("-1.0", "4294967296.0", format!("return ({t})(int64_t)value;")),
        IntTy::I64 | IntTy::Isize => (
            "-9223372036854775808.0",
            "9223372036854775808.0",
            format!("return ({t})value;"),
        ),
        IntTy::U64 | IntTy::Usize => (
            "-1.0",
            "18446744073709551616.0",
            format!("if (value < 0.0) return 0;\n    return ({t})value;"),
        ),
    };
    let _ = writeln!(
        out,
        "static inline {t} ae_f64_to_{n}_trunc(double value, size_t line, size_t column) {{\n\
             if (!isfinite(value) || value <= {low} || value >= {high}) {{\n\
                 ae_fail_at(\"float-to-integer cast out of range\", line, column);\n\
             }}\n\
             {body}\n\
         }}"
    );
}

/// Wrapping, saturating and checked helpers for one width, used by the
/// `wrapping_*`/`saturating_*`/`checked_*` integer methods.
fn emit_int_method_helpers(out: &mut String, ity: IntTy) {
    let t = ity.c_name();
    let n = ity.name();
    let (min_expr, max_expr) = int_c_bounds(ity);
    if ity.signed() {
        let u = match ity {
            IntTy::I8 => "uint8_t",
            IntTy::I16 => "uint16_t",
            IntTy::I32 => "uint32_t",
            IntTy::I64 => "uint64_t",
            IntTy::Isize => "uintptr_t",
            _ => unreachable!(),
        };
        let _ = writeln!(out, "static inline {t} ae_wrap_add_{n}({t} a, {t} b) {{ AE_WRAP_BIN_S({t}, {u}, +, a, b); }}");
        let _ = writeln!(out, "static inline {t} ae_wrap_sub_{n}({t} a, {t} b) {{ AE_WRAP_BIN_S({t}, {u}, -, a, b); }}");
        let _ = writeln!(out, "static inline {t} ae_wrap_mul_{n}({t} a, {t} b) {{ AE_WRAP_BIN_S({t}, {u}, *, a, b); }}");
        let _ = writeln!(out, "static inline {t} ae_wrap_neg_{n}({t} a) {{ AE_WRAP_NEG_S({t}, {u}, a); }}");
        let _ = writeln!(out, "static inline {t} ae_sat_add_{n}({t} a, {t} b) {{ AE_SAT_ADD_S({t}, {min_expr}, {max_expr}, a, b); }}");
        let _ = writeln!(out, "static inline {t} ae_sat_sub_{n}({t} a, {t} b) {{ AE_SAT_SUB_S({t}, {min_expr}, {max_expr}, a, b); }}");
        let _ = writeln!(out, "static inline {t} ae_sat_mul_{n}({t} a, {t} b) {{ AE_SAT_MUL_S({t}, {min_expr}, {max_expr}, a, b); }}");
        let _ = writeln!(out, "static inline bool ae_opt_add_{n}({t} a, {t} b, {t} *out) {{ AE_OPT_ADD_S({t}, {min_expr}, {max_expr}, a, b, out); }}");
        let _ = writeln!(out, "static inline bool ae_opt_sub_{n}({t} a, {t} b, {t} *out) {{ AE_OPT_SUB_S({t}, {min_expr}, {max_expr}, a, b, out); }}");
        let _ = writeln!(out, "static inline bool ae_opt_mul_{n}({t} a, {t} b, {t} *out) {{ AE_OPT_MUL_S({t}, {min_expr}, {max_expr}, a, b, out); }}");
        let _ = writeln!(out, "static inline bool ae_opt_div_{n}({t} a, {t} b, {t} *out) {{ AE_OPT_DIV_S({t}, {min_expr}, a, b, out); }}");
        let _ = writeln!(out, "static inline bool ae_opt_mod_{n}({t} a, {t} b, {t} *out) {{ AE_OPT_MOD_S({t}, {min_expr}, a, b, out); }}");
        let _ = writeln!(out, "static inline bool ae_opt_neg_{n}({t} a, {t} *out) {{ AE_OPT_NEG_S({t}, {min_expr}, a, out); }}");
    } else {
        let _ = writeln!(out, "static inline {t} ae_wrap_add_{n}({t} a, {t} b) {{ AE_WRAP_BIN_S({t}, {t}, +, a, b); }}");
        let _ = writeln!(out, "static inline {t} ae_wrap_sub_{n}({t} a, {t} b) {{ AE_WRAP_BIN_S({t}, {t}, -, a, b); }}");
        let _ = writeln!(out, "static inline {t} ae_wrap_mul_{n}({t} a, {t} b) {{ AE_WRAP_BIN_S({t}, {t}, *, a, b); }}");
        let _ = writeln!(out, "static inline {t} ae_wrap_neg_{n}({t} a) {{ AE_WRAP_NEG_S({t}, {t}, a); }}");
        let _ = writeln!(out, "static inline {t} ae_sat_add_{n}({t} a, {t} b) {{ AE_SAT_ADD_U({t}, {max_expr}, a, b); }}");
        let _ = writeln!(out, "static inline {t} ae_sat_sub_{n}({t} a, {t} b) {{ AE_SAT_SUB_U({t}, {max_expr}, a, b); }}");
        let _ = writeln!(out, "static inline {t} ae_sat_mul_{n}({t} a, {t} b) {{ AE_SAT_MUL_U({t}, {max_expr}, a, b); }}");
        let _ = writeln!(out, "static inline bool ae_opt_add_{n}({t} a, {t} b, {t} *out) {{ AE_OPT_ADD_U({t}, {max_expr}, a, b, out); }}");
        let _ = writeln!(out, "static inline bool ae_opt_sub_{n}({t} a, {t} b, {t} *out) {{ AE_OPT_SUB_U({t}, {max_expr}, a, b, out); }}");
        let _ = writeln!(out, "static inline bool ae_opt_mul_{n}({t} a, {t} b, {t} *out) {{ AE_OPT_MUL_U({t}, {max_expr}, a, b, out); }}");
        let _ = writeln!(out, "static inline bool ae_opt_div_{n}({t} a, {t} b, {t} *out) {{ AE_OPT_DIV_U({t}, {max_expr}, a, b, out); }}");
        let _ = writeln!(out, "static inline bool ae_opt_mod_{n}({t} a, {t} b, {t} *out) {{ AE_OPT_MOD_U({t}, {max_expr}, a, b, out); }}");
    }
}

/// One checked `+`, `-` or `*` helper. GCC and Clang lower
/// `__builtin_*_overflow` to the hardware overflow flag (a `jo` after the
/// operation on x86-64); the portable pre-check needs several compares and a
/// branch. Both forms raise the same diagnostic under exactly the same
/// condition, so which one a build uses is invisible to a program.
fn emit_checked_binop(out: &mut String, c_ty: &str, helper: &str, builtin: &str, portable: &str) {
    let _ = writeln!(
        out,
        "static inline {c_ty} ae_{helper}({c_ty} a, {c_ty} b, size_t line, size_t column) {{\n\
         #ifdef AE_BUILTIN_OVERFLOW\n\
             {c_ty} result;\n\
             if ({builtin}(a, b, &result)) {{\n\
                 ae_fail_at(\"integer overflow\", line, column);\n\
             }}\n\
             return result;\n\
         #else\n\
             {portable}\n\
         #endif\n\
         }}"
    );
}

fn emit_int_helpers(out: &mut String, ity: IntTy) {
    let name = ity.name();
    let c_ty = ity.c_name();
    let bits = ity.bits();
    let (min_expr, max_expr) = int_c_bounds(ity);

    let mask_expr = if bits == 64 {
        "UINT64_MAX".to_owned()
    } else {
        format!("((UINT64_C(1) << {bits}) - 1)")
    };

    if ity.signed() {
        emit_checked_binop(
            out,
            c_ty,
            &format!("add_{name}"),
            "__builtin_add_overflow",
            &format!(
                "if ((b > 0 && a > {max_expr} - b) || (b < 0 && a < {min_expr} - b)) {{\n\
                 ae_fail_at(\"integer overflow\", line, column);\n\
                 }}\n\
                 return ({c_ty})((uint64_t)a + (uint64_t)b);"
            ),
        );
        emit_checked_binop(
            out,
            c_ty,
            &format!("sub_{name}"),
            "__builtin_sub_overflow",
            &format!(
                "if ((b < 0 && a > {max_expr} + b) || (b > 0 && a < {min_expr} + b)) {{\n\
                 ae_fail_at(\"integer overflow\", line, column);\n\
                 }}\n\
                 return ({c_ty})((uint64_t)a - (uint64_t)b);"
            ),
        );
        emit_checked_binop(
            out,
            c_ty,
            &format!("mul_{name}"),
            "__builtin_mul_overflow",
            &format!(
                "if (a > 0) {{\n\
                 if (b > 0 && a > {max_expr} / b) {{ ae_fail_at(\"integer overflow\", line, column); }}\n\
                 if (b < 0 && b < {min_expr} / a) {{ ae_fail_at(\"integer overflow\", line, column); }}\n\
                 }} else if (a < 0) {{\n\
                 if (b > 0 && a < {min_expr} / b) {{ ae_fail_at(\"integer overflow\", line, column); }}\n\
                 if (b < 0 && b < {max_expr} / a) {{ ae_fail_at(\"integer overflow\", line, column); }}\n\
                 }}\n\
                 return ({c_ty})((int64_t)a * (int64_t)b);"
            ),
        );
        let _ = writeln!(
            out,
            "static inline {c_ty} ae_div_{name}({c_ty} a, {c_ty} b, size_t line, size_t column) {{\n\
                 if (b == 0) {{ ae_fail_at(\"division by zero\", line, column); }}\n\
                 if (a == {min_expr} && b == -1) {{ ae_fail_at(\"integer overflow\", line, column); }}\n\
                 return ({c_ty})(a / b);\n\
             }}"
        );
        let _ = writeln!(
            out,
            "static inline {c_ty} ae_rem_{name}({c_ty} a, {c_ty} b, size_t line, size_t column) {{\n\
                 if (b == 0) {{ ae_fail_at(\"division by zero\", line, column); }}\n\
                 if (a == {min_expr} && b == -1) {{ ae_fail_at(\"integer overflow\", line, column); }}\n\
                 return ({c_ty})(a % b);\n\
             }}"
        );
        let _ = writeln!(
            out,
            "static inline {c_ty} ae_shl_{name}({c_ty} a, {c_ty} b, size_t line, size_t column) {{\n\
                 if (b < 0 || b >= {bits}) {{ ae_fail_at(\"shift count out of range\", line, column); }}\n\
                 uint64_t raw = ((uint64_t)(int64_t)a) << (unsigned)b;\n\
                 uint64_t mask = {mask_expr};\n\
                 raw &= mask;\n\
                 uint64_t sign_bit = UINT64_C(1) << ({bits} - 1);\n\
                 if ((raw & sign_bit) != 0) {{\n\
                     raw |= ~mask;\n\
                 }}\n\
                 return ({c_ty})(int64_t)raw;\n\
             }}"
        );
        let _ = writeln!(
            out,
            "static inline {c_ty} ae_shr_{name}({c_ty} a, {c_ty} b, size_t line, size_t column) {{\n\
                 if (b < 0 || b >= {bits}) {{ ae_fail_at(\"shift count out of range\", line, column); }}\n\
                 if (a >= 0) {{\n\
                     return ({c_ty})((uint64_t)a >> (unsigned)b);\n\
                 }}\n\
                 return ({c_ty})(int64_t)(~((~(uint64_t)(int64_t)a) >> (unsigned)b));\n\
             }}"
        );
        let _ = writeln!(
            out,
            "static inline {c_ty} ae_neg_{name}({c_ty} a, size_t line, size_t column) {{\n\
                 if (a == {min_expr}) {{ ae_fail_at(\"integer overflow\", line, column); }}\n\
                 return ({c_ty})(-(uint64_t)(int64_t)a);\n\
             }}\n"
        );
    } else {
        emit_checked_binop(
            out,
            c_ty,
            &format!("add_{name}"),
            "__builtin_add_overflow",
            &format!("if (a > {max_expr} - b) {{ ae_fail_at(\"integer overflow\", line, column); }}\n\
                 return ({c_ty})(a + b);"),
        );
        emit_checked_binop(
            out,
            c_ty,
            &format!("sub_{name}"),
            "__builtin_sub_overflow",
            &format!("if (a < b) {{ ae_fail_at(\"integer overflow\", line, column); }}\n\
                 return ({c_ty})(a - b);"),
        );
        emit_checked_binop(
            out,
            c_ty,
            &format!("mul_{name}"),
            "__builtin_mul_overflow",
            &format!("if (b != 0 && a > {max_expr} / b) {{ ae_fail_at(\"integer overflow\", line, column); }}\n\
                 return ({c_ty})(a * b);"),
        );
        let _ = writeln!(
            out,
            "static inline {c_ty} ae_div_{name}({c_ty} a, {c_ty} b, size_t line, size_t column) {{\n\
                 if (b == 0) {{ ae_fail_at(\"division by zero\", line, column); }}\n\
                 return ({c_ty})(a / b);\n\
             }}"
        );
        let _ = writeln!(
            out,
            "static inline {c_ty} ae_rem_{name}({c_ty} a, {c_ty} b, size_t line, size_t column) {{\n\
                 if (b == 0) {{ ae_fail_at(\"division by zero\", line, column); }}\n\
                 return ({c_ty})(a % b);\n\
             }}"
        );
        let _ = writeln!(
            out,
            "static inline {c_ty} ae_shl_{name}({c_ty} a, {c_ty} b, size_t line, size_t column) {{\n\
                 if (b >= {bits}) {{ ae_fail_at(\"shift count out of range\", line, column); }}\n\
                 uint64_t raw = ((uint64_t)a) << (unsigned)b;\n\
                 uint64_t mask = {mask_expr};\n\
                 return ({c_ty})(raw & mask);\n\
             }}"
        );
        let _ = writeln!(
            out,
            "static inline {c_ty} ae_shr_{name}({c_ty} a, {c_ty} b, size_t line, size_t column) {{\n\
                 if (b >= {bits}) {{ ae_fail_at(\"shift count out of range\", line, column); }}\n\
                 return ({c_ty})(a >> (unsigned)b);\n\
             }}\n"
        );
    }
}
