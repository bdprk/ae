use ae_layout::{
    EnumLayout, Layout, StructLayout, TargetSpec, array_layout, c_like_enum_layout, enum_layout,
    fat_pointer_layout, layout_of, struct_layout,
};
use ae_ty::{FloatTy, IntTy, TyKind, TypeInterner};

const ALL_TARGETS: [TargetSpec; 5] = [
    TargetSpec::X86_64WindowsMsvc,
    TargetSpec::X86_64LinuxGnu,
    TargetSpec::Aarch64LinuxGnu,
    TargetSpec::Aarch64AppleDarwin,
    TargetSpec::Wasm32Unknown,
];

fn assert_struct_invariants(sl: &StructLayout, repr_c: bool, context: &str) {
    assert!(
        sl.layout.align.is_power_of_two(),
        "{context}: align {} must be power of two",
        sl.layout.align
    );
    assert_eq!(
        sl.layout.size % sl.layout.align,
        0,
        "{context}: size {} not a multiple of align {}",
        sl.layout.size,
        sl.layout.align
    );
    assert_eq!(
        sl.field_offsets.len(),
        sl.field_layouts.len(),
        "{context}: offset/layout count mismatch"
    );

    let mut non_zst_spans = Vec::new();
    for (idx, (&offset, &field)) in sl
        .field_offsets
        .iter()
        .zip(sl.field_layouts.iter())
        .enumerate()
    {
        assert!(
            field.align.is_power_of_two(),
            "{context}: field {idx} align {} not power of two",
            field.align
        );
        assert_eq!(
            offset % field.align,
            0,
            "{context}: field {idx} offset {offset} not aligned to {}",
            field.align
        );
        let end = offset
            .checked_add(field.size)
            .expect("field end must not overflow");
        assert!(
            end <= sl.layout.size,
            "{context}: field {idx} end {end} exceeds struct size {}",
            sl.layout.size
        );
        assert!(
            sl.layout.align >= field.align,
            "{context}: struct align {} < field {idx} align {}",
            sl.layout.align,
            field.align
        );
        if field.size > 0 {
            non_zst_spans.push((offset, end, idx));
        }
    }

    if repr_c {
        for win in sl.field_offsets.windows(2) {
            assert!(
                win[0] <= win[1],
                "{context}: repr(C) offsets must be monotonic: {} > {}",
                win[0],
                win[1]
            );
        }
    }

    non_zst_spans.sort_by_key(|&(start, end, _)| (start, end));
    for win in non_zst_spans.windows(2) {
        let (s0, e0, i0) = win[0];
        let (s1, _e1, i1) = win[1];
        assert!(
            e0 <= s1,
            "{context}: fields {i0} [{s0}..{e0}) and {i1} [{s1}..) overlap"
        );
    }
}

fn assert_enum_invariants(el: &EnumLayout, variants: &[&[Layout]], context: &str) {
    assert!(
        el.layout.align.is_power_of_two(),
        "{context}: enum align {} must be power of two",
        el.layout.align
    );
    assert_eq!(
        el.layout.size % el.layout.align,
        0,
        "{context}: enum size {} not a multiple of align {}",
        el.layout.size,
        el.layout.align
    );
    assert!(el.tag_align.is_power_of_two());
    assert_eq!(el.tag_offset % el.tag_align, 0);
    assert!(el.layout.align >= el.tag_align);
    assert!(
        el.tag_offset + el.tag_size <= el.payload_offset,
        "{context}: tag [{}, {}) overlaps payload_offset {}",
        el.tag_offset,
        el.tag_offset + el.tag_size,
        el.payload_offset
    );

    if el.variant_layouts.is_empty() {
        assert!(el.tag_offset + el.tag_size <= el.layout.size);
        return;
    }

    assert_eq!(el.variant_layouts.len(), variants.len());
    for (v_idx, (v_layout, v_fields)) in el.variant_layouts.iter().zip(variants.iter()).enumerate()
    {
        assert_struct_invariants(v_layout, true, &format!("{context} variant {v_idx}"));
        if !v_fields.is_empty() {
            assert_eq!(
                el.payload_offset % v_layout.layout.align,
                0,
                "{context}: payload_offset {} not aligned to variant {v_idx} align {}",
                el.payload_offset,
                v_layout.layout.align
            );
            assert!(
                el.layout.align >= v_layout.layout.align,
                "{context}: enum align {} < variant {v_idx} align {}",
                el.layout.align,
                v_layout.layout.align
            );
        }
        assert!(
            el.payload_offset + v_layout.layout.size <= el.layout.size,
            "{context}: variant {v_idx} end exceeds enum size {}",
            el.layout.size
        );
    }
}

#[test]
fn zst_layouts_across_all_targets() {
    let mut interner = TypeInterner::new();
    let arr_u8 = interner.intern_array_elem(TyKind::Int(IntTy::U8));
    let arr_i32 = interner.intern_array_elem(TyKind::Int(IntTy::I32));
    let arr_i64 = interner.intern_array_elem(TyKind::Int(IntTy::I64));
    let arr_unit = interner.intern_array_elem(TyKind::Unit);
    let ptr_i64 = interner.intern_pointee(TyKind::Int(IntTy::I64));
    let arr_ptr = interner.intern_array_elem(TyKind::Ptr(ptr_i64));

    for target in ALL_TARGETS {
        let unit = layout_of(&TyKind::Unit, &interner, target).unwrap();
        assert_eq!(unit, Layout::ZERO);
        assert!(unit.is_zst());
        assert_eq!(unit.stride().unwrap(), 0);

        // Empty structs (repr_c and packed) are ZSTs.
        for repr_c in [true, false] {
            let empty = struct_layout(&[], repr_c).unwrap();
            assert_eq!(empty.layout, Layout::ZERO);
            assert!(empty.layout.is_zst());
            assert_struct_invariants(&empty, repr_c, &format!("{target:?} empty"));
        }

        // Zero-length arrays [T; 0] have size 0 and preserve T's alignment.
        let zst_arrays = [
            (arr_u8, 1),
            (arr_i32, 4),
            (arr_i64, 8),
            (arr_unit, 1),
            (arr_ptr, target.pointer_align()),
        ];
        for (elem_id, expected_align) in zst_arrays {
            let l = layout_of(&TyKind::ArrayOf(elem_id, 0), &interner, target).unwrap();
            assert_eq!(l, Layout { size: 0, align: expected_align });
            assert!(l.is_zst());
            assert_eq!(l.stride().unwrap(), 0);
        }

        // Struct containing ZST fields mixed with non-ZST fields:
        // [i64; 0] elevates alignment to 8 without occupying payload bytes.
        let zst_i64_arr = array_layout(Layout { size: 8, align: 8 }, 0).unwrap();
        let u8_l = layout_of(&TyKind::Int(IntTy::U8), &interner, target).unwrap();
        let u16_l = layout_of(&TyKind::Int(IntTy::U16), &interner, target).unwrap();

        let fields = [unit, u8_l, zst_i64_arr, u16_l, unit];
        for repr_c in [true, false] {
            let sl = struct_layout(&fields, repr_c).unwrap();
            assert_struct_invariants(&sl, repr_c, &format!("{target:?} zst-mixed repr_c={repr_c}"));
            assert_eq!(sl.layout.align, 8);
            assert_eq!(sl.layout.size % 8, 0);
        }
    }
}

#[test]
fn nested_structs_mixed_alignments_invariants_across_all_targets() {
    let mut interner = TypeInterner::new();
    let ptr_u8 = interner.intern_pointee(TyKind::Int(IntTy::U8));
    let slice_u16 = interner.intern_slice_elem(TyKind::Int(IntTy::U16));
    let arr_u8 = interner.intern_array_elem(TyKind::Int(IntTy::U8));
    let arr_i64 = interner.intern_array_elem(TyKind::Int(IntTy::I64));

    for target in ALL_TARGETS {
        let b_l = layout_of(&TyKind::Bool, &interner, target).unwrap();
        let u8_l = layout_of(&TyKind::Int(IntTy::U8), &interner, target).unwrap();
        let u16_l = layout_of(&TyKind::Int(IntTy::U16), &interner, target).unwrap();
        let i32_l = layout_of(&TyKind::Int(IntTy::I32), &interner, target).unwrap();
        let f64_l = layout_of(&TyKind::Float(FloatTy::F64), &interner, target).unwrap();
        let isize_l = layout_of(&TyKind::Int(IntTy::Isize), &interner, target).unwrap();
        let ptr_l = layout_of(&TyKind::Ptr(ptr_u8), &interner, target).unwrap();
        let slice_l = layout_of(&TyKind::Slice(slice_u16), &interner, target).unwrap();
        let arr3_u8 = layout_of(&TyKind::ArrayOf(arr_u8, 3), &interner, target).unwrap();
        let arr2_i64 = layout_of(&TyKind::ArrayOf(arr_i64, 2), &interner, target).unwrap();

        assert_eq!(slice_l, fat_pointer_layout(target).layout);

        for repr_c in [true, false] {
            // Level 1: (bool, u16, u8, i32)
            let inner = struct_layout(&[b_l, u16_l, u8_l, i32_l], repr_c).unwrap();
            assert_struct_invariants(&inner, repr_c, &format!("{target:?} inner repr_c={repr_c}"));

            // Level 2: (arr3_u8, inner, ptr, f64)
            let mid = struct_layout(&[arr3_u8, inner.layout, ptr_l, f64_l], repr_c).unwrap();
            assert_struct_invariants(&mid, repr_c, &format!("{target:?} mid repr_c={repr_c}"));

            // Level 3: (u8, mid, slice, isize, arr2_i64, u16)
            let outer = struct_layout(
                &[u8_l, mid.layout, slice_l, isize_l, arr2_i64, u16_l],
                repr_c,
            )
            .unwrap();
            assert_struct_invariants(&outer, repr_c, &format!("{target:?} outer repr_c={repr_c}"));

            // Packed layout must never exceed repr(C) size for the same field list.
            if !repr_c {
                let outer_c = struct_layout(
                    &[u8_l, mid.layout, slice_l, isize_l, arr2_i64, u16_l],
                    true,
                )
                .unwrap();
                assert!(
                    outer.layout.size <= outer_c.layout.size,
                    "{target:?}: packed size {} > repr(C) size {}",
                    outer.layout.size,
                    outer_c.layout.size
                );
            }
        }
    }

    // Verify 32-bit wasm pointer/slice sizing diverges from 64-bit targets in nested structs.
    let ptr_wasm = layout_of(&TyKind::Ptr(ptr_u8), &interner, TargetSpec::Wasm32Unknown).unwrap();
    let ptr_x64 = layout_of(&TyKind::Ptr(ptr_u8), &interner, TargetSpec::X86_64LinuxGnu).unwrap();
    assert_eq!(ptr_wasm, Layout { size: 4, align: 4 });
    assert_eq!(ptr_x64, Layout { size: 8, align: 8 });
}

#[test]
fn unit_and_payload_enums_invariants_across_all_targets() {
    let mut interner = TypeInterner::new();
    let ptr_i32 = interner.intern_pointee(TyKind::Int(IntTy::I32));
    let slice_u8 = interner.intern_slice_elem(TyKind::Int(IntTy::U8));
    let arr_i32 = interner.intern_array_elem(TyKind::Int(IntTy::I32));
    let arr_i64 = interner.intern_array_elem(TyKind::Int(IntTy::I64));

    for target in ALL_TARGETS {
        // Bare C-like enums of varying variant counts.
        for count in [1usize, 2, 16, 1024] {
            let bare = c_like_enum_layout(count, target);
            assert_enum_invariants(&bare, &[], &format!("{target:?} bare({count})"));
            assert_eq!(bare.layout, Layout { size: 4, align: 4 });
        }

        // Fieldless AE runtime enums (empty union placeholder).
        let fieldless = enum_layout(&[&[], &[], &[]], target).unwrap();
        assert_enum_invariants(&fieldless, &[&[], &[], &[]], &format!("{target:?} fieldless"));
        assert_eq!(fieldless.layout, Layout { size: 8, align: 4 });

        // Multi-variant payload enum with differing alignments.
        let b_l = layout_of(&TyKind::Bool, &interner, target).unwrap();
        let u8_l = layout_of(&TyKind::Int(IntTy::U8), &interner, target).unwrap();
        let u16_l = layout_of(&TyKind::Int(IntTy::U16), &interner, target).unwrap();
        let i32_arr3 = layout_of(&TyKind::ArrayOf(arr_i32, 3), &interner, target).unwrap();
        let i64_l = layout_of(&TyKind::Int(IntTy::I64), &interner, target).unwrap();
        let ptr_l = layout_of(&TyKind::Ptr(ptr_i32), &interner, target).unwrap();
        let slice_l = layout_of(&TyKind::Slice(slice_u8), &interner, target).unwrap();

        let v0: &[Layout] = &[u8_l];
        let v1: &[Layout] = &[u16_l, i32_arr3, b_l];
        let v2: &[Layout] = &[];
        let v3: &[Layout] = &[ptr_l, slice_l];
        let v4: &[Layout] = &[i64_l, u8_l];
        let variants = [v0, v1, v2, v3, v4];

        let tagged = enum_layout(&variants, target).unwrap();
        assert_enum_invariants(&tagged, &variants, &format!("{target:?} tagged"));
        assert_eq!(tagged.tag_offset, 0);
        assert_eq!(tagged.payload_offset, 8);
        assert_eq!(tagged.layout.align, 8);

        // Single-variant payload enum with ZST [i64; 0] vs u8:
        // [i64; 0] has align 8, so payload_offset and enum align must be 8.
        let zst_i64_arr = layout_of(&TyKind::ArrayOf(arr_i64, 0), &interner, target).unwrap();
        let zv0: &[Layout] = &[zst_i64_arr];
        let zv1: &[Layout] = &[u8_l];
        let zst_variants = [zv0, zv1];
        let zst_enum = enum_layout(&zst_variants, target).unwrap();
        assert_enum_invariants(&zst_enum, &zst_variants, &format!("{target:?} zst-enum"));
        assert_eq!(zst_enum.payload_offset, 8);
        assert_eq!(zst_enum.layout.align, 8);
    }
}
