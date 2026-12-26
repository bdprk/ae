use ae_codegen_wasm::{
    StaticDataPool, WasmEmitOptions, WasmSummary, attach_static_data, emit_body_wasm,
    emit_module_wasm, emit_wasm_with_options, encode_module, encode_uleb128,
    lower_module_with_options, validate_wasm_binary,
};
use ae_mir::{
    AggregateKind, BasicBlockData, BasicBlockId, BinOp, Body, ConstValue, Constant, LocalDecl,
    LocalId, LocalKind, Mutability, Operand, Place, ProjectionElem, Rvalue, Statement,
    StatementKind, SwitchTargets, Terminator, TerminatorKind,
};
use ae_ty::{DefId, IntTy, TyKind};

fn local(ty: TyKind, kind: LocalKind) -> LocalDecl {
    LocalDecl::new(ty, Mutability::Mut, kind)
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
    Statement::new(StatementKind::Assign(
        Place::from_local(LocalId(local_id)),
        rvalue,
    ))
}

fn proj(local_id: u32, elems: Vec<ProjectionElem>) -> Place {
    Place::from_local(LocalId(local_id)).with_projection(elems)
}

fn scalar_loop_body(name: &str) -> Body {
    // fn loop_sum(n: i32) -> i32 { sum = 0; i = 0; while i < n { sum += i; i += 1; } sum }
    let mut body = Body::new(name, 1);
    body.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
        local(TyKind::Int(IntTy::I32), LocalKind::Var), // sum
        local(TyKind::Int(IntTy::I32), LocalKind::Var), // i
        local(TyKind::Bool, LocalKind::Temp),           // cond
    ];
    body.basic_blocks = vec![
        // bb0: init
        BasicBlockData::new(
            vec![
                assign(2, Rvalue::Use(const_i32(0))),
                assign(3, Rvalue::Use(const_i32(0))),
            ],
            Some(Terminator::new(TerminatorKind::Goto {
                target: BasicBlockId(1),
            })),
        ),
        // bb1: loop header
        BasicBlockData::new(
            vec![assign(
                4,
                Rvalue::BinaryOp(
                    BinOp::Lt,
                    Operand::Copy(Place::from_local(LocalId(3))),
                    Operand::Copy(Place::from_local(LocalId(1))),
                ),
            )],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(4))),
                targets: SwitchTargets::new(vec![(1, BasicBlockId(2))], BasicBlockId(3)),
            })),
        ),
        // bb2: loop body
        BasicBlockData::new(
            vec![
                assign(
                    2,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(2))),
                        Operand::Copy(Place::from_local(LocalId(3))),
                    ),
                ),
                assign(
                    3,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(3))),
                        const_i32(1),
                    ),
                ),
            ],
            Some(Terminator::new(TerminatorKind::Goto {
                target: BasicBlockId(1),
            })),
        ),
        // bb3: exit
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

#[test]
fn validates_scalar_loop_binary() {
    let wasm = emit_body_wasm(&scalar_loop_body("loop_sum")).expect("emit wasm");
    let summary = validate_wasm_binary(&wasm).expect("validate scalar loop");
    assert_eq!(
        summary,
        WasmSummary {
            type_count: 1,
            func_count: 1,
            has_memory: false,
            global_count: 0,
            export_names: vec!["loop_sum".to_owned()],
            data_segment_count: 0,
        }
    );
}

#[test]
fn validates_multi_function_call_binary() {
    let mut callee = Body::new("inc", 1);
    callee.def = Some(DefId(0));
    callee.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
    ];
    callee.basic_blocks = vec![BasicBlockData::new(
        vec![assign(
            0,
            Rvalue::BinaryOp(
                BinOp::Add,
                Operand::Copy(Place::from_local(LocalId(1))),
                const_i32(1),
            ),
        )],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let mut caller = Body::new("caller", 1);
    caller.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
    ];
    caller.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: Operand::Constant(Constant::new(
                    TyKind::Fn(0),
                    ConstValue::FnDef(DefId(0)),
                )),
                args: vec![Operand::Copy(Place::from_local(LocalId(1)))],
                destination: Place::from_local(LocalId(0)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
    ];

    let wasm = emit_module_wasm(&[callee, caller]).expect("emit multi-fn wasm");
    let summary = validate_wasm_binary(&wasm).expect("validate multi-fn");
    assert_eq!(summary.type_count, 1);
    assert_eq!(summary.func_count, 2);
    assert!(!summary.has_memory);
    assert_eq!(summary.global_count, 0);
    assert_eq!(summary.export_names, vec!["inc", "caller"]);
    assert_eq!(summary.data_segment_count, 0);
}

#[test]
fn validates_struct_and_fixed_array_binary() {
    let mut body = Body::new("struct_and_array", 0);
    body.meta_mut().struct_layouts.insert(
        0,
        vec![TyKind::Int(IntTy::I32), TyKind::Int(IntTy::I64)],
    );
    body.locals = vec![
        local(TyKind::Int(IntTy::I64), LocalKind::ReturnPlace),
        local(TyKind::Struct(0), LocalKind::Var),
        local(TyKind::ArrayOf(0, 2), LocalKind::Var),
        local(TyKind::Int(IntTy::I32), LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                1,
                Rvalue::Aggregate(
                    AggregateKind::Struct(0),
                    vec![const_i32(7), const_i64(42)],
                ),
            ),
            assign(
                2,
                Rvalue::Aggregate(
                    AggregateKind::Array(TyKind::Int(IntTy::I32), 0),
                    vec![const_i32(10), const_i32(20)],
                ),
            ),
            assign(3, Rvalue::Use(const_i32(1))),
            assign(
                0,
                Rvalue::Use(Operand::Copy(proj(1, vec![ProjectionElem::Field(1)]))),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let wasm = emit_body_wasm(&body).expect("emit struct+array wasm");
    let summary = validate_wasm_binary(&wasm).expect("validate struct+array");
    assert_eq!(summary.type_count, 1);
    assert_eq!(summary.func_count, 1);
    assert!(summary.has_memory);
    assert_eq!(summary.global_count, 1);
    assert_eq!(summary.export_names, vec!["struct_and_array", "memory"]);
    assert_eq!(summary.data_segment_count, 0);
}

#[test]
fn validates_payload_enum_and_match_binary() {
    let mut body = Body::new("enum_match", 0);
    body.meta_mut().enum_layouts.insert(
        0,
        vec![vec![], vec![TyKind::Int(IntTy::I32)], vec![TyKind::Int(IntTy::I64)]],
    );
    body.locals = vec![
        local(TyKind::Int(IntTy::I64), LocalKind::ReturnPlace),
        local(TyKind::Enum("Val", 0), LocalKind::Var),
        local(TyKind::Int(IntTy::I64), LocalKind::Temp),
    ];
    body.basic_blocks = vec![
        BasicBlockData::new(
            vec![
                assign(
                    1,
                    Rvalue::Aggregate(AggregateKind::Enum(0, 2), vec![const_i64(99)]),
                ),
                assign(2, Rvalue::Discriminant(Place::from_local(LocalId(1)))),
            ],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(2))),
                targets: SwitchTargets::new(
                    vec![(0, BasicBlockId(1)), (2, BasicBlockId(2))],
                    BasicBlockId(1),
                ),
            })),
        ),
        BasicBlockData::new(
            vec![assign(0, Rvalue::Use(const_i64(0)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        BasicBlockData::new(
            vec![assign(
                0,
                Rvalue::Use(Operand::Copy(proj(
                    1,
                    vec![ProjectionElem::Downcast(2), ProjectionElem::Field(0)],
                ))),
            )],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];

    let wasm = emit_body_wasm(&body).expect("emit enum+match wasm");
    let summary = validate_wasm_binary(&wasm).expect("validate enum+match");
    assert_eq!(summary.type_count, 1);
    assert_eq!(summary.func_count, 1);
    assert!(summary.has_memory);
    assert_eq!(summary.global_count, 1);
    assert_eq!(summary.export_names, vec!["enum_match", "memory"]);
    assert_eq!(summary.data_segment_count, 0);
}

#[test]
fn validates_wasi_start_and_static_data_binary() {
    let mut main_body = Body::new("main", 0);
    main_body.locals = vec![local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace)];
    main_body.basic_blocks = vec![BasicBlockData::new(
        vec![assign(0, Rvalue::Use(const_i32(0)))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let opts = WasmEmitOptions {
        export_memory: true,
        wasi_start: true,
    };
    let wasi_wasm = emit_wasm_with_options(std::slice::from_ref(&main_body), opts)
        .expect("emit wasi _start wasm");
    let wasi_summary = validate_wasm_binary(&wasi_wasm).expect("validate wasi _start");
    assert_eq!(wasi_summary.func_count, 2);
    assert!(wasi_summary.export_names.contains(&"_start".to_owned()));
    assert!(wasi_summary.export_names.contains(&"main".to_owned()));

    let mut module = lower_module_with_options(&[main_body], opts).expect("lower");
    let mut pool = StaticDataPool::new();
    pool.intern(b"hello\0", 1);
    pool.intern(b"world\0", 4);
    attach_static_data(&mut module, &pool, opts);

    let data_wasm = encode_module(&module);
    let data_summary = validate_wasm_binary(&data_wasm).expect("validate static data wasm");
    assert!(data_summary.has_memory);
    assert_eq!(data_summary.global_count, 1);
    assert_eq!(data_summary.data_segment_count, 2);
    assert!(data_summary.export_names.contains(&"memory".to_owned()));
    assert!(data_summary.export_names.contains(&"_start".to_owned()));
}

#[test]
fn rejects_corrupted_binaries_with_descriptive_errors() {
    let valid = emit_body_wasm(&scalar_loop_body("loop_sum")).expect("emit valid wasm");

    // 1. Bad magic
    let mut bad_magic = valid.clone();
    bad_magic[0..4].copy_from_slice(b"\0bad");
    let err = validate_wasm_binary(&bad_magic).expect_err("bad magic must fail");
    assert!(err.contains("magic"), "unexpected error: {err}");

    // 2. Bad version
    let mut bad_ver = valid.clone();
    bad_ver[4] = 2;
    let err = validate_wasm_binary(&bad_ver).expect_err("bad version must fail");
    assert!(err.contains("version"), "unexpected error: {err}");

    // 3. Truncated LEB128
    let mut truncated_leb = valid[..8].to_vec();
    truncated_leb.push(0x01); // Type section id
    truncated_leb.push(0x80); // Unterminated ULEB128 length
    let err = validate_wasm_binary(&truncated_leb).expect_err("truncated leb128 must fail");
    assert!(err.contains("truncated ULEB128"), "unexpected error: {err}");

    // 4. Mismatched function vs code count
    let mut mismatched = valid.clone();
    // Function section is section 3 right after Type section; find section 3 payload count byte
    let mut pos = 8;
    while pos < mismatched.len() {
        let id = mismatched[pos];
        pos += 1;
        let (len, consumed) = ae_codegen_wasm::decode_uleb128(&mismatched[pos..]).unwrap();
        pos += consumed;
        if id == 10 {
            // Corrupt code section body count from 1 to 2
            mismatched[pos] = 2;
            break;
        }
        pos += len as usize;
    }
    let err = validate_wasm_binary(&mismatched).expect_err("mismatched func/code must fail");
    assert!(err.contains("does not match"), "unexpected error: {err}");

    // 5. Out-of-order sections (emit Export section 7 after Code section 10)
    let mut out_of_order = valid[..8].to_vec();
    out_of_order.extend_from_slice(&[1, 4, 1, 0x60, 0, 0]); // Type section
    out_of_order.extend_from_slice(&[3, 2, 1, 0]); // Function section
    out_of_order.extend_from_slice(&[10, 4, 1, 2, 0, 0x0B]); // Code section
    out_of_order.extend_from_slice(&[7, 5, 1, 1, b'f', 0x00, 0]); // Export section out of order
    let err = validate_wasm_binary(&out_of_order).expect_err("out-of-order sections must fail");
    assert!(err.contains("out of order"), "unexpected error: {err}");

    // 6. Out-of-bounds export index
    let mut oob_export = valid[..8].to_vec();
    oob_export.extend_from_slice(&[1, 4, 1, 0x60, 0, 0]); // 1 type: () -> ()
    oob_export.extend_from_slice(&[3, 2, 1, 0]); // 1 func: type 0
    // Export section: 1 export "f", kind=0 (func), index=5 (out of bounds)
    oob_export.extend_from_slice(&[7, 5, 1, 1, b'f', 0x00, 5]);
    oob_export.extend_from_slice(&[10, 4, 1, 2, 0, 0x0B]); // 1 code body
    let err = validate_wasm_binary(&oob_export).expect_err("oob export must fail");
    assert!(err.contains("out-of-bounds"), "unexpected error: {err}");

    // 7. Function body missing trailing 0x0b end
    let mut missing_end = valid[..8].to_vec();
    missing_end.extend_from_slice(&[1, 4, 1, 0x60, 0, 0]);
    missing_end.extend_from_slice(&[3, 2, 1, 0]);
    missing_end.extend_from_slice(&[10, 4, 1, 2, 0, 0x01]); // nop instead of end
    let err = validate_wasm_binary(&missing_end).expect_err("missing 0x0b end must fail");
    assert!(err.contains("0x0b"), "unexpected error: {err}");

    // 8. Exact section payload length mismatch (truncated payload)
    let mut bad_sec_len = valid[..8].to_vec();
    bad_sec_len.push(1);
    encode_uleb128(99, &mut bad_sec_len);
    bad_sec_len.extend_from_slice(&[1, 0x60, 0, 0]);
    let err = validate_wasm_binary(&bad_sec_len).expect_err("truncated section payload must fail");
    assert!(err.contains("truncated"), "unexpected error: {err}");
}
