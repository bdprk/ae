use std::fs;
use std::process::Command;

use ae_layout::{Layout, StructLayout, TargetSpec, fat_pointer_layout, layout_of, struct_layout};
use ae_ty::{FloatTy, IntTy, TyKind, TypeInterner};

fn resolve_ae_cc() -> String {
    match std::env::var("AE_CC") {
        Ok(cc) if !cc.trim().is_empty() => cc,
        _ => "gcc".to_string(),
    }
}

fn parse_probe_row(stdout: &str, key: &str) -> Vec<u64> {
    stdout
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{key}=")))
        .unwrap_or_else(|| panic!("missing key `{key}` in C11 probe output:\n{stdout}"))
        .split(',')
        .map(|part| {
            part.trim()
                .parse::<u64>()
                .unwrap_or_else(|e| panic!("invalid integer `{part}` for `{key}`: {e}"))
        })
        .collect()
}

fn assert_scalar_matches(stdout: &str, key: &str, expected: Layout) {
    let actual = parse_probe_row(stdout, key);
    assert_eq!(
        actual,
        vec![expected.size, expected.align],
        "scalar layout mismatch for `{key}`"
    );
}

fn assert_struct_matches(stdout: &str, key: &str, expected: &StructLayout) {
    let actual = parse_probe_row(stdout, key);
    let mut want = vec![expected.layout.size, expected.layout.align];
    want.extend_from_slice(&expected.field_offsets);
    assert_eq!(actual, want, "struct layout/offset mismatch for `{key}`");
}

#[test]
fn c11_sizeof_and_offsetof_probe_matches_host_abi() {
    let cc = resolve_ae_cc();
    let target = TargetSpec::host();
    let mut interner = TypeInterner::new();

    let i8_l = layout_of(&TyKind::Int(IntTy::I8), &interner, target).unwrap();
    let i16_l = layout_of(&TyKind::Int(IntTy::I16), &interner, target).unwrap();
    let i32_l = layout_of(&TyKind::Int(IntTy::I32), &interner, target).unwrap();
    let i64_l = layout_of(&TyKind::Int(IntTy::I64), &interner, target).unwrap();
    let isize_l = layout_of(&TyKind::Int(IntTy::Isize), &interner, target).unwrap();
    let u8_l = layout_of(&TyKind::Int(IntTy::U8), &interner, target).unwrap();
    let u16_l = layout_of(&TyKind::Int(IntTy::U16), &interner, target).unwrap();
    let u32_l = layout_of(&TyKind::Int(IntTy::U32), &interner, target).unwrap();
    let u64_l = layout_of(&TyKind::Int(IntTy::U64), &interner, target).unwrap();
    let usize_l = layout_of(&TyKind::Int(IntTy::Usize), &interner, target).unwrap();
    let f32_l = layout_of(&TyKind::Float(FloatTy::F32), &interner, target).unwrap();
    let f64_l = layout_of(&TyKind::Float(FloatTy::F64), &interner, target).unwrap();
    let bool_l = layout_of(&TyKind::Bool, &interner, target).unwrap();

    // Mixed-alignment #[repr(C)] structs
    let mixed_a = struct_layout(&[u8_l, i64_l, u16_l, i32_l], true).unwrap();
    let ascending = struct_layout(&[i8_l, i16_l, i32_l, i64_l], true).unwrap();
    let trailing_pad = struct_layout(&[i64_l, u8_l], true).unwrap();

    // Nested #[repr(C)] structs
    let nested_a = struct_layout(&[u8_l, mixed_a.layout, u16_l, trailing_pad.layout], true).unwrap();
    let nested_b = struct_layout(&[ascending.layout, u8_l, i32_l], true).unwrap();

    // Fat pointer (ptr, usize)
    let slice_id = interner.intern_slice_elem(TyKind::Int(IntTy::U8));
    let slice_l = layout_of(&TyKind::Slice(slice_id), &interner, target).unwrap();
    let fat_ptr = fat_pointer_layout(target);
    assert_eq!(fat_ptr.layout, slice_l);

    let c_src = r#"
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

typedef struct {
    uint8_t a;
    int64_t b;
    uint16_t c;
    int32_t d;
} MixedA;

typedef struct {
    int8_t a;
    int16_t b;
    int32_t c;
    int64_t d;
} Ascending;

typedef struct {
    int64_t a;
    uint8_t b;
} TrailingPad;

typedef struct {
    uint8_t tag;
    MixedA inner;
    uint16_t mid;
    TrailingPad tail;
} NestedA;

typedef struct {
    Ascending head;
    uint8_t flag;
    int32_t count;
} NestedB;

typedef struct {
    const void *ptr;
    uintptr_t len;
} FatPtr;

int main(void) {
    printf("i8=%zu,%zu\n", sizeof(int8_t), _Alignof(int8_t));
    printf("i16=%zu,%zu\n", sizeof(int16_t), _Alignof(int16_t));
    printf("i32=%zu,%zu\n", sizeof(int32_t), _Alignof(int32_t));
    printf("i64=%zu,%zu\n", sizeof(int64_t), _Alignof(int64_t));
    printf("u8=%zu,%zu\n", sizeof(uint8_t), _Alignof(uint8_t));
    printf("u16=%zu,%zu\n", sizeof(uint16_t), _Alignof(uint16_t));
    printf("u32=%zu,%zu\n", sizeof(uint32_t), _Alignof(uint32_t));
    printf("u64=%zu,%zu\n", sizeof(uint64_t), _Alignof(uint64_t));
    printf("isize=%zu,%zu\n", sizeof(intptr_t), _Alignof(intptr_t));
    printf("usize=%zu,%zu\n", sizeof(uintptr_t), _Alignof(uintptr_t));
    printf("f32=%zu,%zu\n", sizeof(float), _Alignof(float));
    printf("f64=%zu,%zu\n", sizeof(double), _Alignof(double));
    printf("bool=%zu,%zu\n", sizeof(bool), _Alignof(bool));

    printf("mixed_a=%zu,%zu,%zu,%zu,%zu,%zu\n",
        sizeof(MixedA), _Alignof(MixedA),
        offsetof(MixedA, a), offsetof(MixedA, b),
        offsetof(MixedA, c), offsetof(MixedA, d));
    printf("ascending=%zu,%zu,%zu,%zu,%zu,%zu\n",
        sizeof(Ascending), _Alignof(Ascending),
        offsetof(Ascending, a), offsetof(Ascending, b),
        offsetof(Ascending, c), offsetof(Ascending, d));
    printf("trailing_pad=%zu,%zu,%zu,%zu\n",
        sizeof(TrailingPad), _Alignof(TrailingPad),
        offsetof(TrailingPad, a), offsetof(TrailingPad, b));
    printf("nested_a=%zu,%zu,%zu,%zu,%zu,%zu\n",
        sizeof(NestedA), _Alignof(NestedA),
        offsetof(NestedA, tag), offsetof(NestedA, inner),
        offsetof(NestedA, mid), offsetof(NestedA, tail));
    printf("nested_b=%zu,%zu,%zu,%zu,%zu\n",
        sizeof(NestedB), _Alignof(NestedB),
        offsetof(NestedB, head), offsetof(NestedB, flag),
        offsetof(NestedB, count));
    printf("fat_ptr=%zu,%zu,%zu,%zu\n",
        sizeof(FatPtr), _Alignof(FatPtr),
        offsetof(FatPtr, ptr), offsetof(FatPtr, len));
    return 0;
}
"#;

    let pid = std::process::id();
    let c_path = std::env::temp_dir().join(format!("ae_c11_abi_probe_{pid}.c"));
    let exe_name = if cfg!(windows) {
        format!("ae_c11_abi_probe_{pid}.exe")
    } else {
        format!("ae_c11_abi_probe_{pid}")
    };
    let exe_path = std::env::temp_dir().join(exe_name);

    fs::write(&c_path, c_src).expect("write C11 probe source");
    let compile = Command::new(&cc)
        .arg("-std=c11")
        .arg(&c_path)
        .arg("-o")
        .arg(&exe_path)
        .output()
        .unwrap_or_else(|e| panic!("failed to invoke C compiler `{cc}`: {e}"));
    assert!(
        compile.status.success(),
        "C11 probe compile with `{cc}` failed:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );

    let run = Command::new(&exe_path).output().expect("run C11 ABI probe");
    let _ = fs::remove_file(&c_path);
    let _ = fs::remove_file(&exe_path);
    assert!(
        run.status.success(),
        "C11 ABI probe exited with status {:?}",
        run.status.code()
    );

    let stdout = String::from_utf8(run.stdout).expect("probe stdout must be UTF-8");

    for (key, layout) in [
        ("i8", i8_l),
        ("i16", i16_l),
        ("i32", i32_l),
        ("i64", i64_l),
        ("u8", u8_l),
        ("u16", u16_l),
        ("u32", u32_l),
        ("u64", u64_l),
        ("isize", isize_l),
        ("usize", usize_l),
        ("f32", f32_l),
        ("f64", f64_l),
        ("bool", bool_l),
    ] {
        assert_scalar_matches(&stdout, key, layout);
    }

    assert_struct_matches(&stdout, "mixed_a", &mixed_a);
    assert_struct_matches(&stdout, "ascending", &ascending);
    assert_struct_matches(&stdout, "trailing_pad", &trailing_pad);
    assert_struct_matches(&stdout, "nested_a", &nested_a);
    assert_struct_matches(&stdout, "nested_b", &nested_b);
    assert_struct_matches(&stdout, "fat_ptr", &fat_ptr);
}
