#![forbid(unsafe_code)]

use std::error::Error;

use ae_codegen_wasm::{
    DEFAULT_DATA_BASE, StaticDataPool, WASM_TARGET, WasmCodegenError, WasmEmitError,
    WasmEmitOptions, attach_static_data, emit_wasm_checked, emit_wasm_checked_with_options,
    emit_wat_with_options, encode_module, format_wat, lower_module_with_options,
    validate_wasm_binary,
};
use ae_layout::{enum_layout, layout_of};
use ae_mir::{
    AggregateKind, BasicBlockData, BasicBlockId, BinOp, Body, ConstFloat, ConstValue, Constant,
    LocalDecl, LocalId, LocalKind, Mutability, Operand, Place, ProjectionElem, Rvalue, Statement,
    StatementKind, SwitchTargets, Terminator, TerminatorKind,
};
use ae_ty::{DefId, FloatTy, IntTy, TyKind, TypeInterner};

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

fn const_f64(v: f64) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Float(FloatTy::F64),
        ConstValue::Float(ConstFloat::from_f64(v)),
    ))
}

fn assign(local_id: u32, rvalue: Rvalue) -> Statement {
    Statement::new(StatementKind::Assign(
        Place::from_local(LocalId(local_id)),
        rvalue,
    ))
}

fn proj(local_id: u32, elems: Vec<ProjectionElem>) -> Place {
    Place::from_local(LocalId(local_id)).with_projection(elems)
}

fn deep_loop_and_switch_leaf(def_id: u32) -> Body {
    // 3-level nested loop (i in 0..n, j in 0..3, k in 0..2) with a 6-way SwitchInt on (i + j + k) & 7.
    let mut body = Body::new("stage_0", 1);
    body.def = Some(DefId(def_id));
    body.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace), // 0: ret
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),         // 1: n
        local(TyKind::Int(IntTy::I32), LocalKind::Var),         // 2: acc
        local(TyKind::Int(IntTy::I32), LocalKind::Var),         // 3: i
        local(TyKind::Int(IntTy::I32), LocalKind::Var),         // 4: j
        local(TyKind::Int(IntTy::I32), LocalKind::Var),         // 5: k
        local(TyKind::Bool, LocalKind::Temp),                   // 6: cond
        local(TyKind::Int(IntTy::I32), LocalKind::Temp),        // 7: sum
        local(TyKind::Int(IntTy::I32), LocalKind::Temp),        // 8: tag
    ];

    let goto = |t: u32| {
        Some(Terminator::new(TerminatorKind::Goto {
            target: BasicBlockId(t),
        }))
    };

    body.basic_blocks = vec![
        // bb0: init acc=0, i=0 -> bb1
        BasicBlockData::new(
            vec![
                assign(2, Rvalue::Use(const_i32(0))),
                assign(3, Rvalue::Use(const_i32(0))),
            ],
            goto(1),
        ),
        // bb1: outer header i < n -> bb2 else bb14
        BasicBlockData::new(
            vec![assign(
                6,
                Rvalue::BinaryOp(
                    BinOp::Lt,
                    Operand::Copy(Place::from_local(LocalId(3))),
                    Operand::Copy(Place::from_local(LocalId(1))),
                ),
            )],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(6))),
                targets: SwitchTargets::new(vec![(1, BasicBlockId(2))], BasicBlockId(14)),
            })),
        ),
        // bb2: init j=0 -> bb3
        BasicBlockData::new(vec![assign(4, Rvalue::Use(const_i32(0)))], goto(3)),
        // bb3: mid header j < 3 -> bb4 else bb13
        BasicBlockData::new(
            vec![assign(
                6,
                Rvalue::BinaryOp(
                    BinOp::Lt,
                    Operand::Copy(Place::from_local(LocalId(4))),
                    const_i32(3),
                ),
            )],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(6))),
                targets: SwitchTargets::new(vec![(1, BasicBlockId(4))], BasicBlockId(13)),
            })),
        ),
        // bb4: init k=0 -> bb5
        BasicBlockData::new(vec![assign(5, Rvalue::Use(const_i32(0)))], goto(5)),
        // bb5: inner header k < 2 -> bb6 else bb12
        BasicBlockData::new(
            vec![assign(
                6,
                Rvalue::BinaryOp(
                    BinOp::Lt,
                    Operand::Copy(Place::from_local(LocalId(5))),
                    const_i32(2),
                ),
            )],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(6))),
                targets: SwitchTargets::new(vec![(1, BasicBlockId(6))], BasicBlockId(12)),
            })),
        ),
        // bb6: tag = (i + j + k) & 7, 6-way SwitchInt -> bb7..bb11 or bb11
        BasicBlockData::new(
            vec![
                assign(
                    7,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(3))),
                        Operand::Copy(Place::from_local(LocalId(4))),
                    ),
                ),
                assign(
                    7,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(7))),
                        Operand::Copy(Place::from_local(LocalId(5))),
                    ),
                ),
                assign(
                    8,
                    Rvalue::BinaryOp(
                        BinOp::BitAnd,
                        Operand::Copy(Place::from_local(LocalId(7))),
                        const_i32(7),
                    ),
                ),
            ],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(8))),
                targets: SwitchTargets::new(
                    vec![
                        (0, BasicBlockId(7)),
                        (1, BasicBlockId(8)),
                        (2, BasicBlockId(9)),
                        (3, BasicBlockId(10)),
                        (4, BasicBlockId(11)),
                    ],
                    BasicBlockId(11),
                ),
            })),
        ),
        // bb7..bb11: branch arms -> k += 1 -> bb5
        BasicBlockData::new(
            vec![
                assign(
                    2,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(2))),
                        const_i32(1),
                    ),
                ),
                assign(
                    5,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(5))),
                        const_i32(1),
                    ),
                ),
            ],
            goto(5),
        ),
        BasicBlockData::new(
            vec![
                assign(
                    2,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(2))),
                        const_i32(3),
                    ),
                ),
                assign(
                    5,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(5))),
                        const_i32(1),
                    ),
                ),
            ],
            goto(5),
        ),
        BasicBlockData::new(
            vec![
                assign(
                    2,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(2))),
                        const_i32(5),
                    ),
                ),
                assign(
                    5,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(5))),
                        const_i32(1),
                    ),
                ),
            ],
            goto(5),
        ),
        BasicBlockData::new(
            vec![
                assign(
                    2,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(2))),
                        const_i32(7),
                    ),
                ),
                assign(
                    5,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(5))),
                        const_i32(1),
                    ),
                ),
            ],
            goto(5),
        ),
        BasicBlockData::new(
            vec![
                assign(
                    2,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(2))),
                        const_i32(11),
                    ),
                ),
                assign(
                    5,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(5))),
                        const_i32(1),
                    ),
                ),
            ],
            goto(5),
        ),
        // bb12: j += 1 -> bb3
        BasicBlockData::new(
            vec![assign(
                4,
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(4))),
                    const_i32(1),
                ),
            )],
            goto(3),
        ),
        // bb13: i += 1 -> bb1
        BasicBlockData::new(
            vec![assign(
                3,
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(3))),
                    const_i32(1),
                ),
            )],
            goto(1),
        ),
        // bb14: ret = acc
        BasicBlockData::new(
            vec![assign(
                0,
                Rvalue::Use(Operand::Copy(Place::from_local(LocalId(2)))),
            )],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];

    body
}

fn chain_caller(stage: u32, callee_def: u32) -> Body {
    let name = format!("stage_{stage}");
    let mut body = Body::new(Box::leak(name.into_boxed_str()), 1);
    body.def = Some(DefId(stage));
    body.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
        local(TyKind::Int(IntTy::I32), LocalKind::Temp),
    ];
    body.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: Operand::Constant(Constant::new(
                    TyKind::Fn(0),
                    ConstValue::FnDef(DefId(callee_def)),
                )),
                args: vec![Operand::Copy(Place::from_local(LocalId(1)))],
                destination: Place::from_local(LocalId(2)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(
            vec![assign(
                0,
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(2))),
                    const_i32(stage as i32),
                ),
            )],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];
    body
}

#[test]
fn checked_api_returns_structured_emit_and_validation_errors() {
    let empty_err = emit_wasm_checked(&[]).expect_err("empty module must fail");
    assert_eq!(empty_err, WasmCodegenError::Emit(WasmEmitError::EmptyModule));
    assert!(empty_err.source().is_some());
    assert!(empty_err.to_string().contains("zero bodies"));

    let val_err = WasmCodegenError::Validation("invalid wasm magic header".to_owned());
    assert!(val_err.source().is_none());
    assert!(val_err.to_string().contains("invalid wasm magic header"));
}

#[test]
fn stress_deep_loops_multiway_switch_and_ten_func_call_chain_deterministic() {
    let mut bodies = Vec::with_capacity(10);
    bodies.push(deep_loop_and_switch_leaf(0));
    for stage in 1..10u32 {
        bodies.push(chain_caller(stage, stage - 1));
    }

    let (wasm1, summary1) = emit_wasm_checked(&bodies).expect("emit checked 10-func chain");
    let (wasm2, summary2) = emit_wasm_checked(&bodies).expect("emit checked deterministic");

    assert_eq!(wasm1, wasm2, "checked WASM output must be byte-for-byte deterministic");
    assert_eq!(summary1, summary2);
    assert_eq!(summary1.func_count, 10);
    assert!(!summary1.has_memory);
    assert_eq!(summary1.global_count, 0);
    assert_eq!(summary1.data_segment_count, 0);
    assert_eq!(
        summary1.export_names,
        (0..10).map(|i| format!("stage_{i}")).collect::<Vec<_>>()
    );
}

#[test]
fn stress_large_nested_struct_fixed_array_and_tuple_stack_frames() {
    // Struct(0) = { x: i64, y: f64, z: i32 } (size=24, align=8)
    // Struct(2) = tuple (i64, i16)
    // Struct(1) = { inner: Struct(0), arr: [i32; 8], pair: Struct(2) }
    let tuple_ty = TyKind::Struct(2);
    let arr_ty = TyKind::ArrayOf(0, 8);

    let mut body = Body::new("large_stack_frame", 1);
    body.meta_mut().struct_layouts.insert(
        0,
        vec![TyKind::Int(IntTy::I64), TyKind::Float(FloatTy::F64), TyKind::Int(IntTy::I32)],
    );
    body.meta_mut().struct_layouts.insert(
        2,
        vec![TyKind::Int(IntTy::I64), TyKind::Int(IntTy::I16)],
    );
    body.meta_mut().struct_layouts.insert(
        1,
        vec![TyKind::Struct(0), arr_ty, tuple_ty],
    );
    body.locals = vec![
        local(TyKind::Int(IntTy::I64), LocalKind::ReturnPlace), // 0
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),         // 1: idx
        local(TyKind::Struct(0), LocalKind::Temp),              // 2
        local(arr_ty, LocalKind::Temp),                         // 3
        local(tuple_ty, LocalKind::Temp),                       // 4
        local(TyKind::Struct(1), LocalKind::Var),               // 5
        local(TyKind::Int(IntTy::I32), LocalKind::Temp),        // 6: arr[idx]
        local(TyKind::Int(IntTy::I64), LocalKind::Temp),        // 7: pair.0
    ];

    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                2,
                Rvalue::Aggregate(
                    AggregateKind::Struct(0),
                    vec![const_i64(11), const_f64(2.25), const_i32(33)],
                ),
            ),
            assign(
                3,
                Rvalue::Aggregate(
                    AggregateKind::Array(TyKind::Int(IntTy::I32), 0),
                    (0..8).map(|v| const_i32(v * 10)).collect(),
                ),
            ),
            assign(
                4,
                Rvalue::Aggregate(
                    AggregateKind::Tuple,
                    vec![const_i64(900), const_i16(7)],
                ),
            ),
            assign(
                5,
                Rvalue::Aggregate(
                    AggregateKind::Struct(1),
                    vec![
                        Operand::Copy(Place::from_local(LocalId(2))),
                        Operand::Copy(Place::from_local(LocalId(3))),
                        Operand::Copy(Place::from_local(LocalId(4))),
                    ],
                ),
            ),
            Statement::new(StatementKind::Assign(
                proj(5, vec![ProjectionElem::Field(1), ProjectionElem::Index(LocalId(1))]),
                Rvalue::Use(const_i32(777)),
            )),
            assign(
                6,
                Rvalue::Use(Operand::Copy(proj(
                    5,
                    vec![ProjectionElem::Field(1), ProjectionElem::Index(LocalId(1))],
                ))),
            ),
            assign(
                7,
                Rvalue::Use(Operand::Copy(proj(
                    5,
                    vec![ProjectionElem::Field(2), ProjectionElem::Field(0)],
                ))),
            ),
            assign(
                0,
                Rvalue::Use(Operand::Copy(Place::from_local(LocalId(7)))),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let bodies = std::slice::from_ref(&body);
    let (wasm, summary) = emit_wasm_checked(bodies).expect("emit large frame");
    assert!(!wasm.is_empty());
    assert!(summary.has_memory);
    assert_eq!(summary.global_count, 1);
    assert_eq!(summary.func_count, 1);
    assert_eq!(summary.export_names, vec!["large_stack_frame", "memory"]);

    let wat = emit_wat_with_options(bodies, WasmEmitOptions::default()).expect("emit wat");
    assert!(wat.contains("(global $sp (mut i32) (i32.const 65536))"));
    // Verify prologue allocates aligned frame on $sp and epilogue restores $sp.
    assert!(wat.contains("global.get 0"));
    assert!(wat.contains("i32.sub\n    local.tee"));
    assert!(wat.contains("global.set 0"));
}

#[test]
fn stress_payload_enum_wasi_start_and_static_data_combined() {
    // enum Shape { Empty, Circle(i32), Rect(i64, i16) } in main() -> i64
    let interner = TypeInterner::new();
    let l_i32 = layout_of(&TyKind::Int(IntTy::I32), &interner, WASM_TARGET).unwrap();
    let l_i64 = layout_of(&TyKind::Int(IntTy::I64), &interner, WASM_TARGET).unwrap();
    let l_i16 = layout_of(&TyKind::Int(IntTy::I16), &interner, WASM_TARGET).unwrap();
    let expected = enum_layout(&[&[], &[l_i32], &[l_i64, l_i16]], WASM_TARGET).unwrap();

    let mut body = Body::new("main", 0);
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
        local(TyKind::Enum("Shape", 0), LocalKind::Var),
        local(TyKind::Int(IntTy::I32), LocalKind::Temp),
    ];

    let rect_f0 = Place::from_local(LocalId(1))
        .project(ProjectionElem::Downcast(2))
        .project(ProjectionElem::Field(0));
    let rect_f1 = Place::from_local(LocalId(1))
        .project(ProjectionElem::Downcast(2))
        .project(ProjectionElem::Field(1));

    body.basic_blocks = vec![
        BasicBlockData::new(
            vec![
                assign(
                    1,
                    Rvalue::Aggregate(
                        AggregateKind::Enum(0, 2),
                        vec![const_i64(42), const_i16(9)],
                    ),
                ),
                Statement::new(StatementKind::Assign(rect_f1, Rvalue::Use(const_i16(15)))),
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
            vec![assign(0, Rvalue::Use(Operand::Copy(rect_f0)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Unreachable))),
    ];

    let opts = WasmEmitOptions {
        export_memory: true,
        wasi_start: true,
    };
    let bodies = std::slice::from_ref(&body);
    let (checked_wasm, checked_summary) =
        emit_wasm_checked_with_options(bodies, opts).expect("emit checked with wasi_start");
    assert!(!checked_wasm.is_empty());
    assert!(checked_summary.has_memory);
    assert_eq!(checked_summary.func_count, 2);
    assert!(checked_summary.export_names.contains(&"_start".to_owned()));
    assert!(checked_summary.export_names.contains(&"memory".to_owned()));
    assert!(checked_summary.export_names.contains(&"main".to_owned()));

    // Combine with StaticDataPool in one module and validate both binary and WAT markers.
    let mut module = lower_module_with_options(bodies, opts).expect("lower module");
    let mut pool = StaticDataPool::new();
    let msg_off = pool.intern(b"stress-ok\0", 4);
    let tag_off = pool.intern(&[0xDE, 0xAD, 0xBE, 0xEF], 8);
    assert_eq!(msg_off, DEFAULT_DATA_BASE);
    assert!(tag_off > msg_off);
    attach_static_data(&mut module, &pool, opts);

    let full_wasm = encode_module(&module);
    let full_summary = validate_wasm_binary(&full_wasm).expect("validate combined module");
    assert!(full_summary.has_memory);
    assert_eq!(full_summary.data_segment_count, 2);
    assert_eq!(full_summary.func_count, 2);
    assert!(full_summary.export_names.contains(&"_start".to_owned()));

    let wat = format_wat(&module);
    let f0_off = expected.payload_offset + expected.variant_layouts[2].field_offsets[0];
    let f1_off = expected.payload_offset + expected.variant_layouts[2].field_offsets[1];
    assert!(wat.contains("(func $_start"));
    assert!(wat.contains("(export \"_start\" (func 1))"));
    assert!(wat.contains(&format!("(data (i32.const {msg_off}) \"stress-ok\\00\")")));
    assert!(wat.contains(&format!("(data (i32.const {tag_off}) \"\\de\\ad\\be\\ef\")")));
    assert!(wat.contains(&format!("i64.store offset={f0_off}")));
    assert!(wat.contains(&format!("i32.store16 offset={f1_off}")));
}
