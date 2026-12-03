use ae_mir::{
    AssertMessage, BasicBlockData, BasicBlockId, Body, BorrowKind, ConstValue, Constant, LocalDecl,
    LocalId, LocalKind, MirEvalError, MirValue, Mutability, Operand, Place, Rvalue, Statement,
    StatementKind, SwitchTargets, Terminator, TerminatorKind, eval_module,
    opt::{fold_constant_asserts, thread_conditional_jumps},
    optimize_body, validate,
};
use ae_ty::{IntTy, TyKind};

fn i64_ty() -> TyKind {
    TyKind::Int(IntTy::I64)
}

fn bool_ty() -> TyKind {
    TyKind::Bool
}

fn const_i64(v: i128) -> Operand {
    Operand::Constant(Constant::new(i64_ty(), ConstValue::Int(v)))
}

fn const_bool(v: bool) -> Operand {
    Operand::Constant(Constant::new(bool_ty(), ConstValue::Bool(v)))
}

fn assign(local: LocalId, rvalue: Rvalue) -> Statement {
    Statement::new(StatementKind::Assign(Place::from_local(local), rvalue))
}

fn copy_local(id: u32) -> Operand {
    Operand::Copy(Place::from_local(LocalId(id)))
}

fn move_local(id: u32) -> Operand {
    Operand::Move(Place::from_local(LocalId(id)))
}

fn local_decl(ty: TyKind, kind: LocalKind) -> LocalDecl {
    let mutability = match kind {
        LocalKind::Arg => Mutability::Not,
        _ => Mutability::Mut,
    };
    LocalDecl::new(ty, mutability, kind)
}

fn make_body(
    name: &str,
    arg_count: usize,
    locals: Vec<LocalDecl>,
    basic_blocks: Vec<BasicBlockData>,
) -> Body {
    let mut body = Body::new(name, arg_count);
    body.locals = locals;
    body.basic_blocks = basic_blocks;
    body
}

fn eval_single(body: &Body, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    eval_module(std::slice::from_ref(body), &body.name, args)
}

#[test]
fn always_passing_assert_folds_to_goto_preserving_eval_and_validate() {
    for expected in [true, false] {
        let body = make_body(
            "passing_assert",
            0,
            vec![local_decl(i64_ty(), LocalKind::ReturnPlace)],
            vec![
                BasicBlockData::new(
                    vec![],
                    Some(Terminator::new(TerminatorKind::Assert {
                        cond: const_bool(expected),
                        expected,
                        msg: AssertMessage::Custom("should pass".to_string()),
                        target: BasicBlockId(1),
                    })),
                ),
                BasicBlockData::new(
                    vec![assign(LocalId(0), Rvalue::Use(const_i64(42)))],
                    Some(Terminator::new(TerminatorKind::Return)),
                ),
            ],
        );
        validate(&body).expect("valid input body");
        let unopt_val = eval_single(&body, &[]).expect("unopt eval succeeds");

        let mut direct = body.clone();
        assert_eq!(fold_constant_asserts(&mut direct), 1);
        validate(&direct).expect("valid after fold_constant_asserts");
        assert!(matches!(
            direct.basic_blocks[0].terminator.as_ref().map(|t| &t.kind),
            Some(TerminatorKind::Goto {
                target: BasicBlockId(1)
            })
        ));
        assert_eq!(eval_single(&direct, &[]).unwrap(), unopt_val);

        let mut opt_body = body;
        let stats = optimize_body(&mut opt_body);
        assert!(stats.asserts_folded > 0);
        validate(&opt_body).expect("valid after optimize_body");
        assert_eq!(eval_single(&opt_body, &[]).unwrap(), unopt_val);
        assert_eq!(unopt_val, MirValue::Int(42, IntTy::I64));
    }
}

#[test]
fn always_failing_assert_is_preserved_and_traps_identically() {
    for expected in [true, false] {
        let body = make_body(
            "failing_assert",
            0,
            vec![local_decl(i64_ty(), LocalKind::ReturnPlace)],
            vec![
                BasicBlockData::new(
                    vec![],
                    Some(Terminator::new(TerminatorKind::Assert {
                        cond: const_bool(!expected),
                        expected,
                        msg: AssertMessage::Custom("guaranteed trap".to_string()),
                        target: BasicBlockId(1),
                    })),
                ),
                BasicBlockData::new(
                    vec![assign(LocalId(0), Rvalue::Use(const_i64(42)))],
                    Some(Terminator::new(TerminatorKind::Return)),
                ),
            ],
        );
        validate(&body).expect("valid input body");
        let unopt_err = eval_single(&body, &[]).expect_err("unopt eval must trap");

        let mut direct = body.clone();
        assert_eq!(fold_constant_asserts(&mut direct), 0);
        validate(&direct).expect("valid after fold_constant_asserts");
        assert_eq!(eval_single(&direct, &[]).unwrap_err(), unopt_err);

        let mut opt_body = body;
        let stats = optimize_body(&mut opt_body);
        assert_eq!(stats.asserts_folded, 0);
        validate(&opt_body).expect("valid after optimize_body");
        assert_eq!(eval_single(&opt_body, &[]).unwrap_err(), unopt_err);
        assert!(matches!(
            unopt_err,
            MirEvalError::AssertionFailed { ref message, .. } if message == "guaranteed trap"
        ));
    }
}

#[test]
fn constant_known_switch_int_jump_threading_fires_and_preserves_eval() {
    // bb0: switchInt(copy _1) -> [0: bb1, otherwise: bb2]
    // bb1: _2 = 10; goto bb3
    // bb2: _2 = 20; goto bb3
    // bb3: (0 stmts) switchInt(copy _2) -> [10: bb4, 20: bb5, otherwise: bb6]
    // bb4: _0 = 100; return
    // bb5: _0 = 200; return
    // bb6: _0 = 999; return
    let body = make_body(
        "jump_thread_diamond",
        1,
        vec![
            local_decl(i64_ty(), LocalKind::ReturnPlace),
            local_decl(i64_ty(), LocalKind::Arg),
            local_decl(i64_ty(), LocalKind::Var),
        ],
        vec![
            BasicBlockData::new(
                vec![],
                Some(Terminator::new(TerminatorKind::SwitchInt {
                    discr: copy_local(1),
                    targets: SwitchTargets::new(vec![(0, BasicBlockId(1))], BasicBlockId(2)),
                })),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(2), Rvalue::Use(const_i64(10)))],
                Some(Terminator::new(TerminatorKind::Goto {
                    target: BasicBlockId(3),
                })),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(2), Rvalue::Use(const_i64(20)))],
                Some(Terminator::new(TerminatorKind::Goto {
                    target: BasicBlockId(3),
                })),
            ),
            BasicBlockData::new(
                vec![],
                Some(Terminator::new(TerminatorKind::SwitchInt {
                    discr: copy_local(2),
                    targets: SwitchTargets::new(
                        vec![(10, BasicBlockId(4)), (20, BasicBlockId(5))],
                        BasicBlockId(6),
                    ),
                })),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(0), Rvalue::Use(const_i64(100)))],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(0), Rvalue::Use(const_i64(200)))],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(0), Rvalue::Use(const_i64(999)))],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
        ],
    );
    validate(&body).expect("valid input body");

    let unopt_0 = eval_single(&body, &[MirValue::Int(0, IntTy::I64)]).unwrap();
    let unopt_1 = eval_single(&body, &[MirValue::Int(1, IntTy::I64)]).unwrap();
    assert_eq!(unopt_0, MirValue::Int(100, IntTy::I64));
    assert_eq!(unopt_1, MirValue::Int(200, IntTy::I64));

    let mut direct = body.clone();
    assert_eq!(thread_conditional_jumps(&mut direct), 2);
    validate(&direct).expect("valid after thread_conditional_jumps");
    assert_eq!(
        eval_single(&direct, &[MirValue::Int(0, IntTy::I64)]).unwrap(),
        unopt_0
    );
    assert_eq!(
        eval_single(&direct, &[MirValue::Int(1, IntTy::I64)]).unwrap(),
        unopt_1
    );

    let mut opt_body = body;
    let stats = optimize_body(&mut opt_body);
    assert!(stats.jumps_threaded > 0);
    validate(&opt_body).expect("valid after optimize_body");
    assert_eq!(
        eval_single(&opt_body, &[MirValue::Int(0, IntTy::I64)]).unwrap(),
        unopt_0
    );
    assert_eq!(
        eval_single(&opt_body, &[MirValue::Int(1, IntTy::I64)]).unwrap(),
        unopt_1
    );
}

#[test]
fn jump_threading_skips_borrowed_and_live_after_move_locals() {
    // Borrowed local _1: must not be threaded by thread_conditional_jumps.
    let borrowed_body = make_body(
        "borrowed_switch",
        0,
        vec![
            local_decl(i64_ty(), LocalKind::ReturnPlace),
            local_decl(i64_ty(), LocalKind::Var),
            local_decl(TyKind::Ptr(0), LocalKind::Temp),
        ],
        vec![
            BasicBlockData::new(
                vec![
                    assign(
                        LocalId(2),
                        Rvalue::Ref {
                            borrow_kind: BorrowKind::Shared,
                            place: Place::from_local(LocalId(1)),
                        },
                    ),
                    assign(LocalId(1), Rvalue::Use(const_i64(1))),
                ],
                Some(Terminator::new(TerminatorKind::Goto {
                    target: BasicBlockId(1),
                })),
            ),
            BasicBlockData::new(
                vec![],
                Some(Terminator::new(TerminatorKind::SwitchInt {
                    discr: copy_local(1),
                    targets: SwitchTargets::new(vec![(1, BasicBlockId(2))], BasicBlockId(3)),
                })),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(0), Rvalue::Use(const_i64(7)))],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(0), Rvalue::Use(const_i64(9)))],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
        ],
    );
    validate(&borrowed_body).expect("valid borrowed body");
    let mut borrowed_opt = borrowed_body.clone();
    assert_eq!(thread_conditional_jumps(&mut borrowed_opt), 0);
    assert_eq!(
        eval_single(&borrowed_opt, &[]),
        eval_single(&borrowed_body, &[])
    );

    // Move(_1) where _1 is read in target bb2: skipping the move would hide a use-after-move trap.
    let move_body = make_body(
        "move_live_switch",
        0,
        vec![
            local_decl(i64_ty(), LocalKind::ReturnPlace),
            local_decl(i64_ty(), LocalKind::Var),
        ],
        vec![
            BasicBlockData::new(
                vec![assign(LocalId(1), Rvalue::Use(const_i64(1)))],
                Some(Terminator::new(TerminatorKind::Goto {
                    target: BasicBlockId(1),
                })),
            ),
            BasicBlockData::new(
                vec![],
                Some(Terminator::new(TerminatorKind::SwitchInt {
                    discr: move_local(1),
                    targets: SwitchTargets::new(vec![(1, BasicBlockId(2))], BasicBlockId(3)),
                })),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(0), Rvalue::Use(copy_local(1)))],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(0), Rvalue::Use(const_i64(9)))],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
        ],
    );
    validate(&move_body).expect("valid move body");
    let mut move_opt = move_body.clone();
    assert_eq!(thread_conditional_jumps(&mut move_opt), 0);
    assert_eq!(
        eval_single(&move_opt, &[]).unwrap_err(),
        eval_single(&move_body, &[]).unwrap_err()
    );
}
