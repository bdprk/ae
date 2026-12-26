use ae_codegen_wasm::encode::WASM_MAGIC_AND_VERSION;
use ae_codegen_wasm::{
    WASM_TARGET, decode_uleb128, emit_body_wasm, emit_body_wat, emit_module_wasm,
    emit_module_wat,
};
use ae_layout::{Layout, TargetSpec, struct_layout};
use ae_mir::{
    AggregateKind, BasicBlockData, BasicBlockId, Body, ConstFloat, ConstValue, Constant, LocalDecl,
    LocalId, LocalKind, Mutability, Operand, Place, ProjectionElem, Rvalue, Statement,
    StatementKind, SwitchTargets, Terminator, TerminatorKind,
};
use ae_ty::{FloatTy, IntTy, TyKind};

fn local(ty: TyKind, kind: LocalKind) -> LocalDecl {
    LocalDecl::new(ty, Mutability::Mut, kind)
}

fn const_i32(v: i32) -> Operand {
    Operand::Constant(Constant::new(TyKind::Int(IntTy::I32), ConstValue::Int(i128::from(v))))
}

fn const_i64(v: i64) -> Operand {
    Operand::Constant(Constant::new(TyKind::Int(IntTy::I64), ConstValue::Int(i128::from(v))))
}

fn const_f32(v: f32) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Float(FloatTy::F32),
        ConstValue::Float(ConstFloat::from_f64(f64::from(v))),
    ))
}

fn const_f64(v: f64) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Float(FloatTy::F64),
        ConstValue::Float(ConstFloat::from_f64(v)),
    ))
}

fn const_u8(v: u8) -> Operand {
    Operand::Constant(Constant::new(TyKind::Int(IntTy::U8), ConstValue::Int(i128::from(v))))
}

fn const_i16(v: i16) -> Operand {
    Operand::Constant(Constant::new(TyKind::Int(IntTy::I16), ConstValue::Int(i128::from(v))))
}

fn proj(local: u32, elems: Vec<ProjectionElem>) -> Place {
    Place::from_local(LocalId(local)).with_projection(elems)
}

fn parse_sections(wasm: &[u8]) -> Vec<(u8, &[u8])> {
    assert!(wasm.len() >= 8);
    assert_eq!(&wasm[0..8], &WASM_MAGIC_AND_VERSION);
    let mut sections = Vec::new();
    let mut pos = 8;
    while pos < wasm.len() {
        let id = wasm[pos];
        pos += 1;
        let (len, consumed) = decode_uleb128(&wasm[pos..]).expect("valid section length");
        pos += consumed;
        let end = pos + (len as usize);
        sections.push((id, &wasm[pos..end]));
        pos = end;
    }
    assert_eq!(pos, wasm.len(), "section lengths must sum to module size");
    sections
}

#[test]
fn linear_memory_and_sp_global_encoded_in_wasm_and_wat() {
    let mut body = Body::new("array_sum_const", 0);
    let arr_ty = TyKind::ArrayOf(0, 3);
    body.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(arr_ty, LocalKind::Temp),
        local(TyKind::Int(IntTy::I32), LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(1)),
                Rvalue::Aggregate(
                    AggregateKind::Array(TyKind::Int(IntTy::I32), 0),
                    vec![const_i32(10), const_i32(20), const_i32(30)],
                ),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(2)),
                Rvalue::Use(const_i32(1)),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::Use(Operand::Copy(proj(
                    1,
                    vec![ProjectionElem::Index(LocalId(2))],
                ))),
            )),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let wasm = emit_body_wasm(&body).expect("emit wasm");
    let sections = parse_sections(&wasm);
    let ids: Vec<u8> = sections.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, vec![1, 3, 5, 6, 7, 10]);

    // Section 5: 1 memory, min=1, no max
    assert_eq!(sections[2].1, &[0x01, 0x00, 0x01]);
    // Section 6: 1 global, i32 (0x7F), mutable (0x01), i32.const 65536 (0x41 0x80 0x80 0x04), end (0x0B)
    assert_eq!(
        sections[3].1,
        &[0x01, 0x7F, 0x01, 0x41, 0x80, 0x80, 0x04, 0x0B]
    );
    // Section 7: 2 exports (func "array_sum_const" + memory "memory" kind=0x02 idx=0)
    assert!(sections[4].1.windows(8).any(|w| w == b"\x06memory\x02"));

    let wat = emit_body_wat(&body).expect("emit wat");
    assert!(wat.contains("(memory (export \"memory\") 1)"));
    assert!(wat.contains("(global $sp (mut i32) (i32.const 65536))"));
    assert!(wat.contains("global.get 0"));
    assert!(wat.contains("global.set 0"));
}

#[test]
fn fixed_array_indexing_store_load_and_bounds_check_trap() {
    // fn(idx: i32) -> i32 { let mut arr = [1, 2, 3, 4]; arr[idx] = 99; arr[idx] }
    let mut body = Body::new("arr_dyn_index", 1);
    let arr_ty = TyKind::ArrayOf(0, 4);
    body.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
        local(arr_ty, LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(2)),
                Rvalue::Aggregate(
                    AggregateKind::Array(TyKind::Int(IntTy::I32), 0),
                    vec![const_i32(1), const_i32(2), const_i32(3), const_i32(4)],
                ),
            )),
            Statement::new(StatementKind::Assign(
                proj(2, vec![ProjectionElem::Index(LocalId(1))]),
                Rvalue::Use(const_i32(99)),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::Use(Operand::Copy(proj(
                    2,
                    vec![ProjectionElem::Index(LocalId(1))],
                ))),
            )),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let wasm = emit_body_wasm(&body).expect("emit wasm");
    let sections = parse_sections(&wasm);
    let code_sec = sections.iter().find(|(id, _)| *id == 10).unwrap().1;
    // Bounds check uses i32.ge_u (0x4F), if (0x04 0x40), unreachable (0x00), end (0x0B)
    assert!(code_sec.windows(4).any(|w| w == [0x4F, 0x04, 0x40, 0x00]));
    // Contains i32.store (0x36) and i32.load (0x28)
    assert!(code_sec.contains(&0x36));
    assert!(code_sec.contains(&0x28));

    let wat = emit_body_wat(&body).expect("emit wat");
    assert!(wat.contains("i32.const 4\n"));
    assert!(wat.contains("i32.ge_u"));
    assert!(wat.contains("unreachable"));
    assert!(wat.contains("i32.store"));
    assert!(wat.contains("i32.load"));
    assert!(wat.contains("i32.const 16")); // 4 * 4 = 16 byte frame
}

#[test]
fn struct_field_offsets_match_wasm32_target_and_restore_sp() {
    // Struct(0) = { a: u8, b: i64, c: f32, d: f64, e: i16 }
    // Under TargetSpec::Wasm32Unknown (repr_c = true):
    // a (1,1) @ 0, b (8,8) @ 8, c (4,4) @ 16, d (8,8) @ 24, e (2,2) @ 32 -> size=40, align=8
    assert_eq!(WASM_TARGET, TargetSpec::Wasm32Unknown);
    let expected = struct_layout(
        &[
            Layout { size: 1, align: 1 },
            Layout { size: 8, align: 8 },
            Layout { size: 4, align: 4 },
            Layout { size: 8, align: 8 },
            Layout { size: 2, align: 2 },
        ],
        true,
    )
    .unwrap();
    assert_eq!(expected.field_offsets, vec![0, 8, 16, 24, 32]);
    assert_eq!(expected.layout, Layout { size: 40, align: 8 });

    let mut body = Body::new("struct_fields_all_widths", 0);
    body.meta_mut().struct_layouts.insert(
        0,
        vec![
            TyKind::Int(IntTy::U8),
            TyKind::Int(IntTy::I64),
            TyKind::Float(FloatTy::F32),
            TyKind::Float(FloatTy::F64),
            TyKind::Int(IntTy::I16),
        ],
    );
    body.locals = vec![
        local(TyKind::Float(FloatTy::F64), LocalKind::ReturnPlace),
        local(TyKind::Struct(0), LocalKind::Temp),
        local(TyKind::Int(IntTy::U8), LocalKind::Temp),
        local(TyKind::Int(IntTy::I64), LocalKind::Temp),
        local(TyKind::Float(FloatTy::F32), LocalKind::Temp),
        local(TyKind::Int(IntTy::I16), LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(1)),
                Rvalue::Aggregate(
                    AggregateKind::Struct(0),
                    vec![
                        const_u8(7),
                        const_i64(42),
                        const_f32(1.5),
                        const_f64(2.5),
                        const_i16(-3),
                    ],
                ),
            )),
            // Mutate field 3 (f64 @ offset 24)
            Statement::new(StatementKind::Assign(
                proj(1, vec![ProjectionElem::Field(3)]),
                Rvalue::Use(const_f64(9.25)),
            )),
            // Read each field to exercise all load widths
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(2)),
                Rvalue::Use(Operand::Copy(proj(
                    1,
                    vec![ProjectionElem::Field(0)],
                ))),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(3)),
                Rvalue::Use(Operand::Copy(proj(
                    1,
                    vec![ProjectionElem::Field(1)],
                ))),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(4)),
                Rvalue::Use(Operand::Copy(proj(
                    1,
                    vec![ProjectionElem::Field(2)],
                ))),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(5)),
                Rvalue::Use(Operand::Copy(proj(
                    1,
                    vec![ProjectionElem::Field(4)],
                ))),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::Use(Operand::Copy(proj(
                    1,
                    vec![ProjectionElem::Field(3)],
                ))),
            )),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let wasm = emit_body_wasm(&body).expect("emit wasm");
    let sections = parse_sections(&wasm);
    let code_sec = sections.iter().find(|(id, _)| *id == 10).unwrap().1;
    // Verify store/load opcodes for i8 (0x3A/0x2D), i64 (0x37/0x29), f32 (0x38/0x2A), f64 (0x39/0x2B), i16 (0x3B/0x2E)
    for &op in &[0x3A, 0x2D, 0x37, 0x29, 0x38, 0x2A, 0x39, 0x2B, 0x3B, 0x2E] {
        assert!(code_sec.contains(&op), "expected opcode 0x{op:02X} in code section");
    }

    let wat = emit_body_wat(&body).expect("emit wat");
    assert!(wat.contains("i32.store8\n"));
    assert!(wat.contains("i64.store offset=8"));
    assert!(wat.contains("f32.store offset=16"));
    assert!(wat.contains("f64.store offset=24"));
    assert!(wat.contains("i32.store16 offset=32"));
    assert!(wat.contains("i32.load8_u\n"));
    assert!(wat.contains("i64.load offset=8"));
    assert!(wat.contains("f32.load offset=16"));
    assert!(wat.contains("f64.load offset=24"));
    assert!(wat.contains("i32.load16_s offset=32"));

    // Verify prologue ($sp - 40) and epilogue (fp + 40 -> $sp) before return
    assert!(wat.contains("i32.const 40\n    i32.sub\n    local.tee"));
    assert!(wat.contains("i32.const 40\n    i32.add\n    global.set 0\n    local.get"));
}

#[test]
fn scalar_and_aggregate_module_with_nested_copy_and_control_flow() {
    // Body 0: scalar helper
    let mut scalar_fn = Body::new("id_i32", 1);
    scalar_fn.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
    ];
    scalar_fn.basic_blocks = vec![BasicBlockData::new(
        vec![Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(0)),
            Rvalue::Use(Operand::Copy(Place::from_local(LocalId(1)))),
        ))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    // Body 1: Struct(0) = { pair: [i32; 2], flag: bool }
    let mut agg_fn = Body::new("copy_and_branch", 1);
    let pair_ty = TyKind::ArrayOf(0, 2);
    agg_fn.meta_mut().struct_layouts.insert(0, vec![pair_ty, TyKind::Bool]);
    agg_fn.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::Bool, LocalKind::Arg),
        local(pair_ty, LocalKind::Temp),
        local(TyKind::Struct(0), LocalKind::Temp),
        local(TyKind::Struct(0), LocalKind::Temp),
    ];
    agg_fn.basic_blocks = vec![
        BasicBlockData::new(
            vec![
                Statement::new(StatementKind::Assign(
                    Place::from_local(LocalId(2)),
                    Rvalue::Aggregate(
                        AggregateKind::Array(TyKind::Int(IntTy::I32), 0),
                        vec![const_i32(11), const_i32(22)],
                    ),
                )),
                Statement::new(StatementKind::Assign(
                    Place::from_local(LocalId(3)),
                    Rvalue::Aggregate(
                        AggregateKind::Struct(0),
                        vec![
                            Operand::Copy(Place::from_local(LocalId(2))),
                            Operand::Copy(Place::from_local(LocalId(1))),
                        ],
                    ),
                )),
                Statement::new(StatementKind::Assign(
                    Place::from_local(LocalId(4)),
                    Rvalue::Use(Operand::Copy(Place::from_local(LocalId(3)))),
                )),
            ],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(proj(
                    4,
                    vec![ProjectionElem::Field(1)],
                )),
                targets: SwitchTargets::new(vec![(1, BasicBlockId(1))], BasicBlockId(2)),
            })),
        ),
        BasicBlockData::new(
            vec![Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::Len(proj(
                    4,
                    vec![ProjectionElem::Field(0)],
                )),
            ))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        BasicBlockData::new(
            vec![Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::Use(const_i32(0)),
            ))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];

    let bodies = [scalar_fn, agg_fn];
    let wasm = emit_module_wasm(&bodies).expect("emit module wasm");
    let ids: Vec<u8> = parse_sections(&wasm).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, vec![1, 3, 5, 6, 7, 10]);

    let wat = emit_module_wat(&bodies).expect("emit module wat");
    assert!(wat.contains("(memory (export \"memory\") 1)"));
    assert!(wat.contains("(global $sp (mut i32) (i32.const 65536))"));
    // Both return blocks in copy_and_branch restore $sp before returning
    assert_eq!(wat.matches("global.set 0").count(), 3); // 1 prologue + 2 return epilogues
}
