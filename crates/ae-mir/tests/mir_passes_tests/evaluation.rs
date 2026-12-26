use super::*;

#[test]
fn eval_traps_uninit_use_after_move_assert_unreachable_and_step_limit() {
    // 1. Uninitialized read
    let mut uninit_body = Body::new("uninit", 0);
    uninit_body.locals = vec![
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::Var),
    ];
    uninit_body.basic_blocks = vec![BasicBlockData::new(
        vec![assign(
            LocalId(0),
            Rvalue::Use(Operand::Copy(Place::from_local(LocalId(1)))),
        )],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    assert_eq!(
        eval_body(&uninit_body, &[]),
        Err(MirEvalError::UninitializedRead {
            block: BasicBlockId(0),
            local: LocalId(1),
        })
    );

    // 2. Use after move
    let mut uam_body = Body::new("uam", 0);
    uam_body.locals = vec![
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::Var),
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::Temp),
    ];
    uam_body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(LocalId(1), Rvalue::Use(const_i64(7))),
            assign(LocalId(2), Rvalue::Use(Operand::Move(Place::from_local(LocalId(1))))),
            assign(LocalId(0), Rvalue::Use(Operand::Copy(Place::from_local(LocalId(1))))),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    assert_eq!(
        eval_body(&uam_body, &[]),
        Err(MirEvalError::UseAfterMove {
            block: BasicBlockId(0),
            local: LocalId(1),
        })
    );

    // 3. Assert failure
    let mut assert_body = Body::new("assert_fail", 0);
    assert_body.locals = vec![LocalDecl::new(TyKind::Unit, Mutability::Mut, LocalKind::ReturnPlace)];
    assert_body.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Assert {
                cond: const_bool(false),
                expected: true,
                msg: AssertMessage::Custom("boom".to_string()),
                target: BasicBlockId(1),
            })),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
    ];
    assert_eq!(
        eval_body(&assert_body, &[]),
        Err(MirEvalError::AssertionFailed {
            block: BasicBlockId(0),
            message: "boom".to_string(),
        })
    );

    // 4. Unreachable executed
    let mut unreach_body = Body::new("unreach", 0);
    unreach_body.locals = vec![LocalDecl::new(TyKind::Unit, Mutability::Mut, LocalKind::ReturnPlace)];
    unreach_body.basic_blocks = vec![BasicBlockData::new(
        vec![],
        Some(Terminator::new(TerminatorKind::Unreachable)),
    )];
    assert_eq!(
        eval_body(&unreach_body, &[]),
        Err(MirEvalError::UnreachableExecuted {
            block: BasicBlockId(0),
        })
    );

    // 5. Infinite loop step guard
    let mut inf_body = Body::new("inf", 0);
    inf_body.locals = vec![LocalDecl::new(TyKind::Unit, Mutability::Mut, LocalKind::ReturnPlace)];
    inf_body.basic_blocks = vec![BasicBlockData::new(
        vec![],
        Some(Terminator::new(TerminatorKind::Goto {
            target: BasicBlockId(0),
        })),
    )];
    assert_eq!(
        eval_body_with_limit(&inf_body, &[], 50),
        Err(MirEvalError::StepLimitExceeded { limit: 50 })
    );
}

#[test]
fn eval_aggregates_projections_casts_and_floats() {
    let mut body = Body::new("agg_cast", 1);
    body.locals = vec![
        LocalDecl::new(TyKind::Float(FloatTy::F64), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(i64_ty(), Mutability::Not, LocalKind::Arg),
        LocalDecl::new(TyKind::Struct(0), Mutability::Mut, LocalKind::Temp),
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::Temp),
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::Temp),
    ];

    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                LocalId(2),
                Rvalue::Aggregate(
                    AggregateKind::Struct(0),
                    vec![Operand::Copy(Place::from_local(LocalId(1))), const_i64(8)],
                ),
            ),
            assign(
                LocalId(3),
                Rvalue::Use(Operand::Copy(
                    Place::from_local(LocalId(2)).project(ProjectionElem::Field(0)),
                )),
            ),
            assign(
                LocalId(4),
                Rvalue::UnaryOp(UnOp::Neg, Operand::Copy(Place::from_local(LocalId(3)))),
            ),
            assign(
                LocalId(0),
                Rvalue::Cast(
                    CastKind::IntToFloat,
                    Operand::Copy(Place::from_local(LocalId(4))),
                    TyKind::Float(FloatTy::F64),
                ),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let res = eval_body(&body, &[MirValue::i64(12)]).expect("eval succeeds");
    assert_eq!(res, MirValue::Float(-12.0, FloatTy::F64));

    // Also verify ConstFloat roundtrip in UnaryOp::Neg
    let mut float_body = Body::new("float_neg", 0);
    float_body.locals = vec![LocalDecl::new(
        TyKind::Float(FloatTy::F64),
        Mutability::Mut,
        LocalKind::ReturnPlace,
    )];
    float_body.basic_blocks = vec![BasicBlockData::new(
        vec![assign(
            LocalId(0),
            Rvalue::UnaryOp(
                UnOp::Neg,
                Operand::Constant(Constant::new(
                    TyKind::Float(FloatTy::F64),
                    ConstValue::Float(ConstFloat::from_f64(3.5)),
                )),
            ),
        )],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    assert_eq!(eval_body(&float_body, &[]), Ok(MirValue::f64(-3.5)));
}

#[test]
fn optimize_propagates_local_copies_and_eliminates_dead_temps() {
    use ae_mir::check_body;

    // _0: i64, _1: i64 (arg), _2: i64 (temp), _3: i64 (temp), _4: bool (dead pure temp)
    let mut body = Body::new("copy_prop_dead_temp", 1);
    body.locals = vec![
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(i64_ty(), Mutability::Not, LocalKind::Arg),
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::Temp),
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::Temp),
        LocalDecl::new(TyKind::Bool, Mutability::Mut, LocalKind::Temp),
    ];

    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            Statement::new(StatementKind::StorageLive(LocalId(2))),
            assign(LocalId(2), Rvalue::Use(Operand::Copy(Place::from_local(LocalId(1))))),
            assign(LocalId(3), Rvalue::Use(Operand::Copy(Place::from_local(LocalId(2))))),
            assign(
                LocalId(4),
                Rvalue::BinaryOp(
                    BinOp::Eq,
                    Operand::Copy(Place::from_local(LocalId(1))),
                    const_i64(7),
                ),
            ),
            assign(
                LocalId(0),
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(3))),
                    const_i64(1),
                ),
            ),
            Statement::new(StatementKind::StorageDead(LocalId(2))),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    validate(&body).expect("valid before opt");
    check_body(&body).expect("borrowck before opt");
    let before = eval_body(&body, &[MirValue::i64(41)]).expect("eval before opt");
    assert_eq!(before, MirValue::i64(42));

    let stats = optimize_body(&mut body);
    validate(&body).expect("valid after opt");
    check_body(&body).expect("borrowck after opt");

    assert!(stats.copies_propagated >= 1);
    assert_eq!(stats.temps_eliminated, 3); // _2, _3, _4 all eliminated
    assert_eq!(body.basic_blocks[0].statements.len(), 1);
    assert_eq!(eval_body(&body, &[MirValue::i64(41)]), Ok(before));
}

#[test]
fn optimize_preserves_trapping_borrowed_owned_and_reassigned_temps() {
    use ae_mir::{BorrowKind, check_body};

    // 1. Dead checked-arithmetic temp must NOT be eliminated (overflow / div-by-zero trap).
    let mut trap_body = Body::new("dead_trap_temp", 1);
    trap_body.locals = vec![
        LocalDecl::new(i8_ty(), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(i8_ty(), Mutability::Not, LocalKind::Arg),
        LocalDecl::new(i8_ty(), Mutability::Mut, LocalKind::Temp),
    ];
    trap_body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                LocalId(2),
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(1))),
                    const_i8(100),
                ),
            ),
            assign(LocalId(0), Rvalue::Use(const_i8(0))),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    let before_trap = eval_body(&trap_body, &[MirValue::Int(50, IntTy::I8)]);
    let stats_trap = optimize_body(&mut trap_body);
    validate(&trap_body).expect("valid after trap opt");
    assert_eq!(stats_trap.temps_eliminated, 0);
    assert_eq!(
        eval_body(&trap_body, &[MirValue::Int(50, IntTy::I8)]),
        before_trap
    );
    assert!(matches!(before_trap, Err(MirEvalError::IntegerOverflow { .. })));

    // 2. Borrowed temp must NOT be eliminated or propagated.
    let mut borrow_body = Body::new("borrowed_temp", 1);
    borrow_body.locals = vec![
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(i64_ty(), Mutability::Not, LocalKind::Arg),
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::Temp),
        LocalDecl::new(TyKind::Ptr(0), Mutability::Not, LocalKind::Temp),
    ];
    borrow_body.meta_mut().pointees.insert(0, i64_ty());
    borrow_body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(LocalId(2), Rvalue::Use(Operand::Copy(Place::from_local(LocalId(1))))),
            assign(
                LocalId(3),
                Rvalue::Ref {
                    borrow_kind: BorrowKind::Shared,
                    place: Place::from_local(LocalId(2)),
                },
            ),
            assign(LocalId(0), Rvalue::Use(Operand::Copy(Place::from_local(LocalId(2))))),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    check_body(&borrow_body).expect("borrowck before");
    let stats_borrow = optimize_body(&mut borrow_body);
    validate(&borrow_body).expect("valid after borrow opt");
    check_body(&borrow_body).expect("borrowck after");
    assert_eq!(stats_borrow.temps_eliminated, 0);

    // 3. Owned temp (String) must NOT be eliminated.
    let mut owned_body = Body::new("owned_temp", 0);
    owned_body.locals = vec![
        LocalDecl::new(TyKind::Unit, Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(TyKind::String, Mutability::Mut, LocalKind::Temp),
    ];
    owned_body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                LocalId(1),
                Rvalue::Use(Operand::Constant(Constant::new(
                    TyKind::String,
                    ConstValue::String("keep".to_string()),
                ))),
            ),
            assign(LocalId(0), Rvalue::Use(Operand::Constant(Constant::new(TyKind::Unit, ConstValue::Unit)))),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    let stats_owned = optimize_body(&mut owned_body);
    validate(&owned_body).expect("valid after owned opt");
    assert_eq!(stats_owned.temps_eliminated, 0);

    // 4. Copy propagation must NOT cross reassignment of the source local.
    let mut reassign_body = Body::new("reassign_src", 1);
    reassign_body.locals = vec![
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::ReturnPlace),
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::Arg),
        LocalDecl::new(i64_ty(), Mutability::Mut, LocalKind::Temp),
    ];
    reassign_body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(LocalId(2), Rvalue::Use(Operand::Copy(Place::from_local(LocalId(1))))),
            assign(LocalId(1), Rvalue::Use(const_i64(99))),
            assign(LocalId(0), Rvalue::Use(Operand::Copy(Place::from_local(LocalId(2))))),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    let before_reassign = eval_body(&reassign_body, &[MirValue::i64(12)]);
    optimize_body(&mut reassign_body);
    validate(&reassign_body).expect("valid after reassign opt");
    assert_eq!(before_reassign, Ok(MirValue::i64(12)));
    assert_eq!(eval_body(&reassign_body, &[MirValue::i64(12)]), before_reassign);
}
