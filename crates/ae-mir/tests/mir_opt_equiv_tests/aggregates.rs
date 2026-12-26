use super::*;

#[test]
fn struct_and_array_aggregate_passing_equivalence() {
    // callee: combine(pair: Struct(1), arr: [i64; 2]) -> [i64; 2]
    // computes (pair.0 + arr[1]) twice in the same block, plus !!flag
    let struct_ty = TyKind::Struct(1);
    let array_ty = TyKind::ArrayOf(2, 2);
    let callee_def = DefId(20);
    let caller_def = DefId(21);

    let mut callee = Body::new("combine", 2);
    callee.def = Some(callee_def);
    callee.locals = vec![
        local_decl(array_ty, LocalKind::ReturnPlace), // _0
        local_decl(struct_ty, LocalKind::Arg),        // _1: pair
        local_decl(array_ty, LocalKind::Arg),         // _2: arr
        local_decl(i64_ty(), LocalKind::Temp),        // _3: pair.0
        local_decl(i64_ty(), LocalKind::Temp),        // _4: arr[1]
        local_decl(i64_ty(), LocalKind::Temp),        // _5: idx 1
        local_decl(i64_ty(), LocalKind::Temp),        // _6: _3 + _4
        local_decl(i64_ty(), LocalKind::Temp),        // _7: _3 + _4 (CSE)
        local_decl(i64_ty(), LocalKind::Temp),        // _8: pair.1
        local_decl(i64_ty(), LocalKind::Temp),        // _9: _7 + _8
    ];
    callee.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(LocalId(5), Rvalue::Use(const_i64(1))),
            assign(
                LocalId(3),
                Rvalue::Use(Operand::Copy(
                    Place::from_local(LocalId(1)).with_projection(vec![ProjectionElem::Field(0)]),
                )),
            ),
            assign(
                LocalId(8),
                Rvalue::Use(Operand::Copy(
                    Place::from_local(LocalId(1)).with_projection(vec![ProjectionElem::Field(1)]),
                )),
            ),
            assign(
                LocalId(4),
                Rvalue::Use(Operand::Copy(
                    Place::from_local(LocalId(2))
                        .with_projection(vec![ProjectionElem::Index(LocalId(5))]),
                )),
            ),
            assign(
                LocalId(6),
                Rvalue::BinaryOp(BinOp::Add, copy_local(3), copy_local(4)),
            ),
            assign(
                LocalId(7),
                Rvalue::BinaryOp(BinOp::Add, copy_local(3), copy_local(4)),
            ),
            assign(
                LocalId(9),
                Rvalue::BinaryOp(BinOp::Add, copy_local(7), copy_local(8)),
            ),
            assign(
                LocalId(0),
                Rvalue::Aggregate(
                    AggregateKind::Array(i64_ty(), 2),
                    vec![copy_local(6), copy_local(9)],
                ),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let mut caller = Body::new("caller", 0);
    caller.def = Some(caller_def);
    caller.locals = vec![
        local_decl(array_ty, LocalKind::ReturnPlace),
        local_decl(struct_ty, LocalKind::Temp),
        local_decl(array_ty, LocalKind::Temp),
    ];
    caller.basic_blocks = vec![
        BasicBlockData::new(
            vec![
                assign(
                    LocalId(1),
                    Rvalue::Aggregate(
                        AggregateKind::Struct(1),
                        vec![const_i64(10), const_i64(20)],
                    ),
                ),
                assign(
                    LocalId(2),
                    Rvalue::Aggregate(
                        AggregateKind::Array(i64_ty(), 2),
                        vec![const_i64(3), const_i64(5)],
                    ),
                ),
            ],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(callee_def),
                args: vec![move_local(1), move_local(2)],
                destination: Place::from_local(LocalId(0)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
    ];

    let before = vec![callee, caller];
    let (after, _, cse) = optimize_module(&before);
    assert_eq!(cse, 1, "expected CSE to fire once in combine");

    let before_res = eval_module(&before, "caller", &[]);
    let after_res = eval_module(&after, "caller", &[]);
    assert_eq!(
        before_res,
        Ok(MirValue::Array(vec![MirValue::i64(15), MirValue::i64(35)]))
    );
    assert_eq!(before_res, after_res);
}

#[test]
fn trapping_overflow_and_div_by_zero_preserve_exact_outcomes() {
    // 1. Checked i8 overflow in callee propagates to caller identically
    let callee_ov_def = DefId(30);
    let mut callee_ov = Body::new("ov_callee", 1);
    callee_ov.def = Some(callee_ov_def);
    callee_ov.locals = vec![
        local_decl(i8_ty(), LocalKind::ReturnPlace),
        local_decl(i8_ty(), LocalKind::Arg),
        local_decl(i8_ty(), LocalKind::Temp),
        local_decl(i8_ty(), LocalKind::Temp),
    ];
    callee_ov.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                LocalId(2),
                Rvalue::BinaryOp(BinOp::Add, copy_local(1), const_i8(100)),
            ),
            assign(
                LocalId(3),
                Rvalue::BinaryOp(BinOp::Add, copy_local(1), const_i8(100)),
            ),
            assign(LocalId(0), Rvalue::Use(copy_local(3))),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let mut caller_ov = Body::new("ov_caller", 1);
    caller_ov.def = Some(DefId(31));
    caller_ov.locals = vec![
        local_decl(i8_ty(), LocalKind::ReturnPlace),
        local_decl(i8_ty(), LocalKind::Arg),
    ];
    caller_ov.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(callee_ov_def),
                args: vec![copy_local(1)],
                destination: Place::from_local(LocalId(0)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
    ];

    let before_ov = vec![callee_ov, caller_ov];
    let (after_ov, _, _) = optimize_module(&before_ov);
    let ov_arg = [MirValue::Int(50, IntTy::I8)];
    let before_ov_res = eval_module(&before_ov, "ov_caller", &ov_arg);
    let after_ov_res = eval_module(&after_ov, "ov_caller", &ov_arg);
    assert!(matches!(
        before_ov_res,
        Err(MirEvalError::IntegerOverflow { .. })
    ));
    assert_eq!(before_ov_res, after_ov_res);

    // 2. Division by zero (including duplicate a / b) must NOT be eliminated or folded
    let mut div_zero = Body::new("div_zero_callee", 2);
    div_zero.def = Some(DefId(32));
    div_zero.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Temp),
    ];
    div_zero.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                LocalId(3),
                Rvalue::BinaryOp(BinOp::Div, copy_local(1), copy_local(2)),
            ),
            assign(
                LocalId(0),
                Rvalue::BinaryOp(BinOp::Div, copy_local(1), copy_local(2)),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let before_dz = vec![div_zero];
    let (after_dz, alg_dz, cse_dz) = optimize_module(&before_dz);
    assert_eq!(alg_dz, 0);
    assert_eq!(cse_dz, 0);
    let dz_args = [MirValue::i64(42), MirValue::i64(0)];
    let before_dz_res = eval_module(&before_dz, "div_zero_callee", &dz_args);
    let after_dz_res = eval_module(&after_dz, "div_zero_callee", &dz_args);
    assert_eq!(
        before_dz_res,
        Err(MirEvalError::DivisionByZero {
            block: BasicBlockId(0)
        })
    );
    assert_eq!(before_dz_res, after_dz_res);
}

#[test]
fn double_not_and_float_neg_zero_and_borrow_soundness() {
    // 1. !!b -> b
    let mut not_body = Body::new("double_not", 1);
    not_body.locals = vec![
        local_decl(TyKind::Bool, LocalKind::ReturnPlace),
        local_decl(TyKind::Bool, LocalKind::Arg),
        local_decl(TyKind::Bool, LocalKind::Temp),
    ];
    not_body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(LocalId(2), Rvalue::UnaryOp(UnOp::Not, copy_local(1))),
            assign(LocalId(0), Rvalue::UnaryOp(UnOp::Not, copy_local(2))),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    let before_not = vec![not_body];
    let (after_not, alg_not, _) = optimize_module(&before_not);
    assert_eq!(alg_not, 1);
    for b in [false, true] {
        assert_eq!(
            eval_module(&before_not, "double_not", &[MirValue::Bool(b)]),
            eval_module(&after_not, "double_not", &[MirValue::Bool(b)])
        );
    }

    // 2. Float x + 0.0 must NOT be algebraically simplified (would change -0.0 sign bit)
    let mut f_body = Body::new("float_neg_zero", 1);
    f_body.locals = vec![
        local_decl(f64_ty(), LocalKind::ReturnPlace),
        local_decl(f64_ty(), LocalKind::Arg),
    ];
    f_body.basic_blocks = vec![BasicBlockData::new(
        vec![assign(
            LocalId(0),
            Rvalue::BinaryOp(BinOp::Add, copy_local(1), const_f64(0.0)),
        )],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    let before_f = vec![f_body];
    let (after_f, alg_f, _) = optimize_module(&before_f);
    assert_eq!(alg_f, 0);
    let b_res = eval_module(&before_f, "float_neg_zero", &[MirValue::Float(-0.0, FloatTy::F64)]);
    let a_res = eval_module(&after_f, "float_neg_zero", &[MirValue::Float(-0.0, FloatTy::F64)]);
    assert_eq!(b_res, a_res);

    // 3. Borrowed local must NOT be CSE'd or eliminated; borrowck must still pass
    let mut borrow_body = Body::new("borrow_cse", 1);
    borrow_body.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Temp),
        local_decl(TyKind::Ptr(0), LocalKind::Temp),
    ];
    borrow_body.meta_mut().pointees.insert(0, i64_ty());
    borrow_body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                LocalId(2),
                Rvalue::BinaryOp(BinOp::Add, copy_local(1), const_i64(1)),
            ),
            assign(
                LocalId(3),
                Rvalue::Ref {
                    borrow_kind: BorrowKind::Shared,
                    place: Place::from_local(LocalId(2)),
                },
            ),
            assign(
                LocalId(0),
                Rvalue::BinaryOp(BinOp::Add, copy_local(1), const_i64(1)),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    check_body(&borrow_body).expect("borrowck before");
    let stats_b = optimize_body(&mut borrow_body);
    validate(&borrow_body).expect("validate after");
    check_body(&borrow_body).expect("borrowck after");
    assert_eq!(stats_b.cse_eliminated, 0);
}
