use super::*;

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
