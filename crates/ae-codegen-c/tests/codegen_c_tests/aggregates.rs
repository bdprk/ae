use super::*;

#[test]
fn multi_function_calls_compile_and_run() {
    let mut helper = Body::new("add_mul", 2);
    helper.def = Some(DefId(1));
    helper.locals = vec![
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Not, LocalKind::Arg),
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Not, LocalKind::Arg),
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::Temp),
    ];
    helper.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                LocalId(3),
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(1))),
                    Operand::Copy(Place::from_local(LocalId(2))),
                ),
            ),
            assign(
                LocalId(0),
                Rvalue::BinaryOp(
                    BinOp::Mul,
                    Operand::Copy(Place::from_local(LocalId(3))),
                    const_i64(2),
                ),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let mut main_body = Body::new("main", 0);
    main_body.def = Some(DefId(0));
    main_body.locals = vec![LocalDecl::new(
        TyKind::Int(IntTy::I64),
        Mutability::Mut,
        LocalKind::ReturnPlace,
    )];
    main_body.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: Operand::Constant(Constant::new(
                    TyKind::Fn(1),
                    ConstValue::FnDef(DefId(1)),
                )),
                args: vec![const_i64(7), const_i64(14)],
                destination: Place::from_local(LocalId(0)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
    ];

    let c_src = emit_module_c(&[helper, main_body], &config_with_main())
        .expect("multi-fn C codegen should succeed");
    let output = compile_and_run_c(&c_src, "multi_fn");
    assert_eq!(output.status.code(), Some(42));
}

#[test]
fn parity_structs_arrays_ref_deref_and_len() {
    let mut body = Body::new("main", 0);
    body.locals = vec![
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Struct(0), Mutability::Mut, LocalKind::Var),
        LocalDecl::new(TyKind::ArrayOf(0, 3), Mutability::Mut, LocalKind::Var),
        LocalDecl::new(TyKind::Int(IntTy::Usize), Mutability::Mut, LocalKind::Temp),
        LocalDecl::new(TyKind::PtrMut(0), Mutability::Mut, LocalKind::Temp),
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::Temp),
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::Temp),
    ];

    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                LocalId(1),
                Rvalue::Aggregate(
                    AggregateKind::Struct(0),
                    vec![const_i64(10), const_i64(25)],
                ),
            ),
            assign(
                LocalId(2),
                Rvalue::Aggregate(
                    AggregateKind::Array(TyKind::Int(IntTy::I64), 0),
                    vec![const_i64(1), const_i64(2), const_i64(3)],
                ),
            ),
            assign(
                LocalId(3),
                Rvalue::Use(Operand::Constant(Constant::new(
                    TyKind::Int(IntTy::Usize),
                    ConstValue::Int(1),
                ))),
            ),
            // _5 = _1.f1 + _2[_3] (25 + 2 = 27)
            assign(
                LocalId(5),
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(1)).project(ProjectionElem::Field(1))),
                    Operand::Copy(
                        Place::from_local(LocalId(2)).project(ProjectionElem::Index(LocalId(3))),
                    ),
                ),
            ),
            // _6 = len(_2) cast to i64 (3)
            assign(
                LocalId(6),
                Rvalue::Cast(
                    CastKind::IntToInt,
                    Operand::Constant(Constant::new(
                        TyKind::Int(IntTy::Usize),
                        ConstValue::Int(0),
                    )),
                    TyKind::Int(IntTy::I64),
                ),
            ),
            assign(LocalId(3), Rvalue::Len(Place::from_local(LocalId(2)))),
            assign(
                LocalId(6),
                Rvalue::Cast(
                    CastKind::IntToInt,
                    Operand::Copy(Place::from_local(LocalId(3))),
                    TyKind::Int(IntTy::I64),
                ),
            ),
            // _0 = _5 + _6 (27 + 3 = 30)
            assign(
                LocalId(0),
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(5))),
                    Operand::Copy(Place::from_local(LocalId(6))),
                ),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    assert_c_parity_i64(&body, "structs_arrays");

    // Also test Ref + Deref in C compilation & execution.
    let mut ptr_body = Body::new("main", 0);
    ptr_body.locals = vec![
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::Var),
        LocalDecl::new(TyKind::PtrMut(0), Mutability::Mut, LocalKind::Temp),
    ];
    ptr_body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(LocalId(1), Rvalue::Use(const_i64(10))),
            assign(
                LocalId(2),
                Rvalue::Ref {
                    borrow_kind: BorrowKind::Mut,
                    place: Place::from_local(LocalId(1)),
                },
            ),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(2)).project(ProjectionElem::Deref),
                Rvalue::Use(const_i64(99)),
            )),
            assign(
                LocalId(0),
                Rvalue::Use(Operand::Copy(Place::from_local(LocalId(1)))),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    let c_src = emit_body_c(&ptr_body, &config_with_main()).expect("ptr C codegen");
    let output = compile_and_run_c(&c_src, "ref_deref");
    assert_eq!(output.status.code(), Some(99));
}

#[test]
fn parity_tagged_enum_set_discriminant_switch_and_downcast() {
    let mut body = Body::new("main", 0);
    body.locals = vec![
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Enum("OptionI64", 0), Mutability::Mut, LocalKind::Var),
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::Temp),
    ];

    body.basic_blocks = vec![
        // bb0: construct variant 1 with payload 33, then SetDiscriminant to 1, read Discriminant -> SwitchInt
        BasicBlockData::new(
            vec![
                assign(
                    LocalId(1),
                    Rvalue::Aggregate(AggregateKind::Enum(0, 1), vec![const_i64(33)]),
                ),
                Statement::new(StatementKind::SetDiscriminant {
                    place: Place::from_local(LocalId(1)),
                    variant_index: 1,
                }),
                assign(LocalId(2), Rvalue::Discriminant(Place::from_local(LocalId(1)))),
            ],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(2))),
                targets: SwitchTargets::new(vec![(0, BasicBlockId(1)), (1, BasicBlockId(2))], BasicBlockId(3)),
            })),
        ),
        // bb1: variant 0 -> 0
        BasicBlockData::new(
            vec![assign(LocalId(0), Rvalue::Use(const_i64(0)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        // bb2: variant 1 -> downcast(1).field(0) + 7 = 40
        BasicBlockData::new(
            vec![assign(
                LocalId(0),
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(
                        Place::from_local(LocalId(1))
                            .project(ProjectionElem::Downcast(1))
                            .project(ProjectionElem::Field(0)),
                    ),
                    const_i64(7),
                ),
            )],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        // bb3: unreachable
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Unreachable))),
    ];

    assert_c_parity_i64(&body, "tagged_enum");
}

#[test]
fn parity_assert_terminator_pass_and_trap() {
    let mut pass_body = Body::new("main", 0);
    pass_body.locals = vec![LocalDecl::new(
        TyKind::Int(IntTy::I64),
        Mutability::Mut,
        LocalKind::ReturnPlace,
    )];
    pass_body.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Assert {
                cond: const_bool(true),
                expected: true,
                msg: AssertMessage::Custom("ok".to_owned()),
                target: BasicBlockId(1),
            })),
        ),
        BasicBlockData::new(
            vec![assign(LocalId(0), Rvalue::Use(const_i64(17)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];
    assert_c_parity_i64(&pass_body, "assert_pass");

    let mut fail_body = pass_body.clone();
    fail_body.basic_blocks[0].terminator = Some(Terminator::new(TerminatorKind::Assert {
        cond: const_bool(false),
        expected: true,
        msg: AssertMessage::Custom("boom".to_owned()),
        target: BasicBlockId(1),
    }));
    assert_c_traps(&fail_body, "assert_fail");
}

#[test]
fn invalid_mir_and_unresolved_calls_return_errors_without_panicking() {
    let empty = Body::new("empty", 0);
    let err = emit_body_c(&empty, &EmitConfig::default()).expect_err("empty body must fail");
    assert!(matches!(err, CodegenError::InvalidMir { .. }));

    let mut bad_call = Body::new("bad_call", 0);
    bad_call.locals = vec![LocalDecl::new(
        TyKind::Unit,
        Mutability::Mut,
        LocalKind::ReturnPlace,
    )];
    bad_call.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: Operand::Constant(Constant::new(
                    TyKind::Fn(99),
                    ConstValue::FnDef(DefId(99)),
                )),
                args: vec![],
                destination: Place::from_local(LocalId(0)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
    ];
    let err = emit_body_c(&bad_call, &EmitConfig::default()).expect_err("unresolved call must fail");
    assert!(matches!(
        err,
        CodegenError::UnresolvedCall {
            def_id: DefId(99),
            ..
        }
    ));
}

#[test]
fn prunes_unused_runtime_helpers_while_keeping_referenced_ones() {
    let mut body = Body::new("main", 0);
    body.locals = vec![LocalDecl::new(
        TyKind::Int(IntTy::I64),
        Mutability::Mut,
        LocalKind::ReturnPlace,
    )];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(0)),
            Rvalue::BinaryOp(
                BinOp::Add,
                Operand::Constant(Constant::new(
                    TyKind::Int(IntTy::I64),
                    ConstValue::Int(1),
                )),
                Operand::Constant(Constant::new(
                    TyKind::Int(IntTy::I64),
                    ConstValue::Int(2),
                )),
            ),
        ))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let c_src = emit_body_c(&body, &EmitConfig::default()).expect("emit minimal body");
    assert!(c_src.contains("ae_add_i64("), "referenced helper must remain");
    assert!(c_src.contains("ae_fail_at("), "failure sink must remain");
    for unused in [
        "ae_net_tcp_",
        "ae_pool_",
        "ae_task_trampoline",
        "ae_map_put",
        "ae_add_i8(",
        "ae_f64_to_u8_trunc(",
        "ae_thread_spawn_ctx",
    ] {
        assert!(
            !c_src.contains(unused),
            "unused runtime helper `{unused}` should be pruned"
        );
    }
}

#[test]
fn pool_runtime_unit_retains_ae_task_entry_fn_typedef() {
    let mut body = Body::new("main", 0);
    body.locals = vec![
        LocalDecl::new(TyKind::Int(IntTy::I64), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::Pool, Mutability::Not, LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return)))];
    let c_src = emit_body_c(&body, &EmitConfig::default()).expect("emit pool local");
    assert!(c_src.contains("typedef void (*ae_task_entry_fn)(void *);"));
    assert!(c_src.contains("ae_pool_task"));
}
