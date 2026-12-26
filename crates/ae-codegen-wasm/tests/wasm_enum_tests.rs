use ae_codegen_wasm::encode::WASM_MAGIC_AND_VERSION;
use ae_codegen_wasm::{WASM_TARGET, decode_uleb128, emit_body_wasm, emit_body_wat};
use ae_layout::{enum_layout, layout_of};
use ae_mir::{
    AggregateKind, BasicBlockData, BasicBlockId, Body, ConstValue, Constant, LocalDecl, LocalId,
    LocalKind, Mutability, Operand, Place, ProjectionElem, Rvalue, Statement, StatementKind,
    SwitchTargets, Terminator, TerminatorKind,
};
use ae_ty::{IntTy, TyKind, TypeInterner};

fn local(ty: TyKind, kind: LocalKind) -> LocalDecl {
    LocalDecl::new(ty, Mutability::Mut, kind)
}

fn const_i16(v: i16) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Int(IntTy::I16),
        ConstValue::Int(i128::from(v)),
    ))
}

fn const_i32(v: i32) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Int(IntTy::I32),
        ConstValue::Int(i128::from(v)),
    ))
}

fn const_i64(v: i64) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Int(IntTy::I64),
        ConstValue::Int(i128::from(v)),
    ))
}

fn assign(local_id: u32, rvalue: Rvalue) -> Statement {
    Statement::new(StatementKind::Assign(Place::from_local(LocalId(local_id)), rvalue))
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
fn unit_enum_construct_discriminant_and_switch_int() {
    // enum Color { Red, Green, Blue } -> construct Green (1), switch on discriminant -> return 20
    let mut body = Body::new("unit_enum_switch", 0);
    let enum_ty = TyKind::Enum("Color", 0);
    body.meta_mut().enum_layouts
        .insert(0, vec![vec![], vec![], vec![]]);
    body.locals = vec![
        local(TyKind::Int(IntTy::I64), LocalKind::ReturnPlace),
        local(enum_ty, LocalKind::Var),
        local(TyKind::Int(IntTy::I64), LocalKind::Temp),
    ];
    body.basic_blocks = vec![
        BasicBlockData::new(
            vec![
                assign(1, Rvalue::Aggregate(AggregateKind::Enum(0, 1), vec![])),
                assign(2, Rvalue::Discriminant(Place::from_local(LocalId(1)))),
            ],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(2))),
                targets: SwitchTargets::new(
                    vec![(0, BasicBlockId(1)), (1, BasicBlockId(2))],
                    BasicBlockId(3),
                ),
            })),
        ),
        BasicBlockData::new(
            vec![assign(0, Rvalue::Use(const_i64(10)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        BasicBlockData::new(
            vec![assign(0, Rvalue::Use(const_i64(20)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        BasicBlockData::new(
            vec![assign(0, Rvalue::Use(const_i64(30)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];

    let wasm1 = emit_body_wasm(&body).expect("emit wasm");
    let wasm2 = emit_body_wasm(&body).expect("emit wasm deterministic");
    assert_eq!(wasm1, wasm2, "WASM binary output must be deterministic");

    let sections = parse_sections(&wasm1);
    let ids: Vec<u8> = sections.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, vec![1, 3, 5, 6, 7, 10]);

    let wat1 = emit_body_wat(&body).expect("emit wat");
    let wat2 = emit_body_wat(&body).expect("emit wat deterministic");
    assert_eq!(wat1, wat2, "WAT output must be deterministic");
    assert!(wat1.contains("(memory (export \"memory\") 1)"));
    assert!(wat1.contains("(global $sp (mut i32) (i32.const 65536))"));
    assert!(wat1.contains("i32.store\n"));
    assert!(wat1.contains("i32.load\n"));
    assert!(wat1.contains("i64.extend_i32_u"));
    assert!(wat1.contains("i64.eq"));
}

#[test]
fn payload_enum_offsets_downcast_field_read_write_and_switch() {
    // enum Shape { Empty, Circle(i32), Rect(i64, i16) }
    let interner = TypeInterner::new();
    let l_i32 = layout_of(&TyKind::Int(IntTy::I32), &interner, WASM_TARGET).unwrap();
    let l_i64 = layout_of(&TyKind::Int(IntTy::I64), &interner, WASM_TARGET).unwrap();
    let l_i16 = layout_of(&TyKind::Int(IntTy::I16), &interner, WASM_TARGET).unwrap();
    let expected = enum_layout(&[&[], &[l_i32], &[l_i64, l_i16]], WASM_TARGET).unwrap();

    // Verify Wasm32Unknown layout: payload_offset=8 (i64 align 8), Rect fields at +0 and +8.
    assert_eq!(expected.payload_offset, 8);
    assert_eq!(expected.variant_layouts[2].field_offsets, vec![0, 8]);

    let mut body = Body::new("payload_enum_match", 0);
    let enum_ty = TyKind::Enum("Shape", 0);
    body.meta_mut().enum_layouts.insert(
        0,
        vec![
            vec![],
            vec![TyKind::Int(IntTy::I32)],
            vec![TyKind::Int(IntTy::I64), TyKind::Int(IntTy::I16)],
        ],
    );
    body.locals = vec![
        local(TyKind::Int(IntTy::I64), LocalKind::ReturnPlace),
        local(enum_ty, LocalKind::Var),
        local(TyKind::Int(IntTy::I32), LocalKind::Temp),
    ];

    let rect_f1_place = Place::from_local(LocalId(1))
        .project(ProjectionElem::Downcast(2))
        .project(ProjectionElem::Field(1));
    let rect_f0_place = Place::from_local(LocalId(1))
        .project(ProjectionElem::Downcast(2))
        .project(ProjectionElem::Field(0));

    body.basic_blocks = vec![
        // bb0: construct Rect(100, 7), mutate field 1 to 9, SetDiscriminant(2), read Discriminant -> i32
        BasicBlockData::new(
            vec![
                assign(
                    1,
                    Rvalue::Aggregate(
                        AggregateKind::Enum(0, 2),
                        vec![const_i64(100), const_i16(7)],
                    ),
                ),
                Statement::new(StatementKind::Assign(
                    rect_f1_place.clone(),
                    Rvalue::Use(const_i16(9)),
                )),
                Statement::new(StatementKind::SetDiscriminant {
                    place: Place::from_local(LocalId(1)),
                    variant_index: 2,
                }),
                assign(2, Rvalue::Discriminant(Place::from_local(LocalId(1)))),
            ],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(2))),
                targets: SwitchTargets::new(
                    vec![(0, BasicBlockId(1)), (1, BasicBlockId(2)), (2, BasicBlockId(3))],
                    BasicBlockId(4),
                ),
            })),
        ),
        BasicBlockData::new(
            vec![assign(0, Rvalue::Use(const_i64(0)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        BasicBlockData::new(
            vec![assign(0, Rvalue::Use(const_i64(1)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        BasicBlockData::new(
            vec![assign(
                0,
                Rvalue::Use(Operand::Copy(rect_f0_place)),
            )],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Unreachable))),
    ];

    let wasm = emit_body_wasm(&body).expect("emit wasm");
    let _sections = parse_sections(&wasm);

    let wat = emit_body_wat(&body).expect("emit wat");
    let f0_off = expected.payload_offset + expected.variant_layouts[2].field_offsets[0];
    let f1_off = expected.payload_offset + expected.variant_layouts[2].field_offsets[1];
    assert!(
        wat.contains(&format!("i64.store offset={f0_off}")),
        "expected i64.store at offset {f0_off}, got:\n{wat}"
    );
    assert!(
        wat.contains(&format!("i32.store16 offset={f1_off}")),
        "expected i32.store16 at offset {f1_off}, got:\n{wat}"
    );
    assert!(
        wat.contains(&format!("i64.load offset={f0_off}")),
        "expected i64.load at offset {f0_off}, got:\n{wat}"
    );
    // Stack frame allocates and restores $sp
    assert!(wat.contains("i32.sub\n    local.tee"));
    assert!(wat.contains("global.set 0"));
}

#[test]
fn enum_with_nested_struct_payload_and_enum_copy() {
    // Struct(0) = { x: i32, y: i32 }, Enum(0) = { None, Some(Struct(0)) }
    let mut body = Body::new("nested_enum_copy", 0);
    body.meta_mut().struct_layouts
        .insert(0, vec![TyKind::Int(IntTy::I32), TyKind::Int(IntTy::I32)]);
    body.meta_mut().enum_layouts
        .insert(0, vec![vec![], vec![TyKind::Struct(0)]]);

    let s_ty = TyKind::Struct(0);
    let e_ty = TyKind::Enum("OptPair", 0);
    body.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(s_ty, LocalKind::Temp),
        local(e_ty, LocalKind::Var),
        local(e_ty, LocalKind::Var),
    ];

    let read_y = Place::from_local(LocalId(3))
        .project(ProjectionElem::Downcast(1))
        .project(ProjectionElem::Field(0))
        .project(ProjectionElem::Field(1));

    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                1,
                Rvalue::Aggregate(AggregateKind::Struct(0), vec![const_i32(11), const_i32(22)]),
            ),
            assign(
                2,
                Rvalue::Aggregate(
                    AggregateKind::Enum(0, 1),
                    vec![Operand::Copy(Place::from_local(LocalId(1)))],
                ),
            ),
            assign(3, Rvalue::Use(Operand::Copy(Place::from_local(LocalId(2))))),
            assign(0, Rvalue::Use(Operand::Copy(read_y))),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let wasm = emit_body_wasm(&body).expect("emit wasm");
    let _sections = parse_sections(&wasm);
    let wat = emit_body_wat(&body).expect("emit wat");
    assert!(wat.contains("i32.load offset="));
}
