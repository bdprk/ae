use ae_mir::{
    BasicBlockData, BasicBlockId, BinOp, Body, BorrowKind, CastKind, ConstValue, Constant,
    LocalDecl, LocalId, LocalKind, MirEvalError, MirValue, Mutability, Operand, Place, Rvalue,
    Statement, StatementKind, SwitchTargets, Terminator, TerminatorKind, eval_module,
    opt::eliminate_dead_stores, opt::simplify_switches, optimize_body, validate,
};
use ae_ty::{IntTy, TyKind};

fn i64_ty() -> TyKind {
    TyKind::Int(IntTy::I64)
}

fn i8_ty() -> TyKind {
    TyKind::Int(IntTy::I8)
}

fn const_i64(v: i128) -> Operand {
    Operand::Constant(Constant::new(i64_ty(), ConstValue::Int(v)))
}

fn const_i8(v: i128) -> Operand {
    Operand::Constant(Constant::new(i8_ty(), ConstValue::Int(v)))
}

fn assign(local: LocalId, rvalue: Rvalue) -> Statement {
    Statement::new(StatementKind::Assign(Place::from_local(local), rvalue))
}

fn copy_local(id: u32) -> Operand {
    Operand::Copy(Place::from_local(LocalId(id)))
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
fn dead_pure_stores_are_removed_and_eval_is_identical() {
    // fn(arg _1: i64) -> i64 {
    //   var _2: i64;
    //   var _3: i64;
    //   _2 = copy _1;        // dead: _3 is dead, so _2 becomes dead too
    //   _3 = copy _2 & 7;    // dead: _3 is never read
    //   _0 = 11;             // dead: overwritten before Return
    //   _0 = 42;             // live at Return
    //   return;
    // }
    let body = make_body(
        "dead_pure",
        1,
        vec![
            local_decl(i64_ty(), LocalKind::ReturnPlace),
            local_decl(i64_ty(), LocalKind::Arg),
            local_decl(i64_ty(), LocalKind::Var),
            local_decl(i64_ty(), LocalKind::Var),
        ],
        vec![BasicBlockData::new(
            vec![
                assign(LocalId(2), Rvalue::Use(copy_local(1))),
                assign(
                    LocalId(3),
                    Rvalue::BinaryOp(BinOp::BitAnd, copy_local(2), const_i64(7)),
                ),
                assign(LocalId(0), Rvalue::Use(const_i64(11))),
                assign(LocalId(0), Rvalue::Use(const_i64(42))),
            ],
            Some(Terminator::new(TerminatorKind::Return)),
        )],
    );
    validate(&body).expect("valid input body");

    let unopt_val = eval_single(&body, &[MirValue::Int(9, IntTy::I64)]).unwrap();

    let mut dse_only = body.clone();
    let dse_removed = eliminate_dead_stores(&mut dse_only);
    assert_eq!(dse_removed, 3);
    validate(&dse_only).expect("valid after DSE");
    assert_eq!(
        eval_single(&dse_only, &[MirValue::Int(9, IntTy::I64)]).unwrap(),
        unopt_val
    );

    let mut opt_body = body;
    let stats = optimize_body(&mut opt_body);
    assert!(stats.dead_stores_removed > 0);
    validate(&opt_body).expect("valid after optimize_body");
    assert_eq!(
        eval_single(&opt_body, &[MirValue::Int(9, IntTy::I64)]).unwrap(),
        unopt_val
    );
    assert_eq!(unopt_val, MirValue::Int(42, IntTy::I64));
}

#[test]
fn trapping_dead_stores_are_preserved_and_still_trap() {
    // 1) Checked i8 overflow into unused Var
    let overflow_body = make_body(
        "trap_overflow",
        1,
        vec![
            local_decl(i64_ty(), LocalKind::ReturnPlace),
            local_decl(i8_ty(), LocalKind::Arg),
            local_decl(i8_ty(), LocalKind::Var),
        ],
        vec![BasicBlockData::new(
            vec![
                assign(
                    LocalId(2),
                    Rvalue::BinaryOp(BinOp::Add, copy_local(1), const_i8(20)),
                ),
                assign(LocalId(0), Rvalue::Use(const_i64(1))),
            ],
            Some(Terminator::new(TerminatorKind::Return)),
        )],
    );
    validate(&overflow_body).expect("valid overflow body");

    let mut opt_overflow = overflow_body.clone();
    let stats_overflow = optimize_body(&mut opt_overflow);
    assert_eq!(stats_overflow.dead_stores_removed, 0);
    assert_eq!(
        eval_single(&overflow_body, &[MirValue::Int(120, IntTy::I8)]),
        eval_single(&opt_overflow, &[MirValue::Int(120, IntTy::I8)])
    );
    assert!(matches!(
        eval_single(&opt_overflow, &[MirValue::Int(120, IntTy::I8)]),
        Err(MirEvalError::IntegerOverflow { .. })
    ));

    // 2) Division by zero into unused Var
    let div_body = make_body(
        "trap_div",
        1,
        vec![
            local_decl(i64_ty(), LocalKind::ReturnPlace),
            local_decl(i64_ty(), LocalKind::Arg),
            local_decl(i64_ty(), LocalKind::Var),
        ],
        vec![BasicBlockData::new(
            vec![
                assign(
                    LocalId(2),
                    Rvalue::BinaryOp(BinOp::Div, const_i64(10), copy_local(1)),
                ),
                assign(LocalId(0), Rvalue::Use(const_i64(7))),
            ],
            Some(Terminator::new(TerminatorKind::Return)),
        )],
    );
    validate(&div_body).expect("valid div body");

    let mut opt_div = div_body.clone();
    let stats_div = optimize_body(&mut opt_div);
    assert_eq!(stats_div.dead_stores_removed, 0);
    assert_eq!(
        eval_single(&div_body, &[MirValue::Int(0, IntTy::I64)]),
        eval_single(&opt_div, &[MirValue::Int(0, IntTy::I64)])
    );
    assert!(matches!(
        eval_single(&opt_div, &[MirValue::Int(0, IntTy::I64)]),
        Err(MirEvalError::DivisionByZero { .. })
    ));

    // 3) Trapping Misc cast (invalid char codepoint) into unused Var
    let cast_body = make_body(
        "trap_cast",
        1,
        vec![
            local_decl(i64_ty(), LocalKind::ReturnPlace),
            local_decl(i64_ty(), LocalKind::Arg),
            local_decl(TyKind::Char, LocalKind::Var),
        ],
        vec![BasicBlockData::new(
            vec![
                assign(
                    LocalId(2),
                    Rvalue::Cast(CastKind::Misc, copy_local(1), TyKind::Char),
                ),
                assign(LocalId(0), Rvalue::Use(const_i64(5))),
            ],
            Some(Terminator::new(TerminatorKind::Return)),
        )],
    );
    validate(&cast_body).expect("valid cast body");

    let mut opt_cast = cast_body.clone();
    let stats_cast = optimize_body(&mut opt_cast);
    assert_eq!(stats_cast.dead_stores_removed, 0);
    assert_eq!(
        eval_single(&cast_body, &[MirValue::Int(-1, IntTy::I64)]),
        eval_single(&opt_cast, &[MirValue::Int(-1, IntTy::I64)])
    );
    assert!(eval_single(&opt_cast, &[MirValue::Int(-1, IntTy::I64)]).is_err());
}

#[test]
fn live_across_branch_and_borrowed_stores_are_preserved() {
    // Live-across-branch:
    // bb0: _2 = copy _1; switchInt(copy _1) -> [0: bb1, otherwise: bb2]
    // bb1: _0 = copy _2; return;
    // bb2: _2 = 99; _0 = copy _2; return;
    let branch_body = make_body(
        "branch_live",
        1,
        vec![
            local_decl(i64_ty(), LocalKind::ReturnPlace),
            local_decl(i64_ty(), LocalKind::Arg),
            local_decl(i64_ty(), LocalKind::Var),
        ],
        vec![
            BasicBlockData::new(
                vec![assign(LocalId(2), Rvalue::Use(copy_local(1)))],
                Some(Terminator::new(TerminatorKind::SwitchInt {
                    discr: copy_local(1),
                    targets: SwitchTargets::new(vec![(0, BasicBlockId(1))], BasicBlockId(2)),
                })),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(0), Rvalue::Use(copy_local(2)))],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
            BasicBlockData::new(
                vec![
                    assign(LocalId(2), Rvalue::Use(const_i64(99))),
                    assign(LocalId(0), Rvalue::Use(copy_local(2))),
                ],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
        ],
    );
    validate(&branch_body).expect("valid branch body");

    let mut dse_branch = branch_body.clone();
    assert_eq!(eliminate_dead_stores(&mut dse_branch), 0);
    for arg in [0, 5] {
        assert_eq!(
            eval_single(&branch_body, &[MirValue::Int(arg, IntTy::I64)]).unwrap(),
            eval_single(&dse_branch, &[MirValue::Int(arg, IntTy::I64)]).unwrap()
        );
    }

    // Borrowed store: _1 is borrowed via Ref, so stores to _1 must not be removed.
    let mut borrowed_body = make_body(
        "borrowed_store",
        0,
        vec![
            local_decl(i64_ty(), LocalKind::ReturnPlace),
            local_decl(i64_ty(), LocalKind::Var),
            LocalDecl::new(TyKind::Ptr(0), Mutability::Not, LocalKind::Temp),
        ],
        vec![BasicBlockData::new(
            vec![
                assign(LocalId(1), Rvalue::Use(const_i64(10))),
                assign(
                    LocalId(2),
                    Rvalue::Ref {
                        borrow_kind: BorrowKind::Mut,
                        place: Place::from_local(LocalId(1)),
                    },
                ),
                assign(LocalId(0), Rvalue::Use(const_i64(0))),
            ],
            Some(Terminator::new(TerminatorKind::Return)),
        )],
    );
    borrowed_body.meta_mut().pointees.insert(0, i64_ty());
    validate(&borrowed_body).expect("valid borrowed body");
    assert_eq!(eliminate_dead_stores(&mut borrowed_body), 0);
}

#[test]
fn redundant_switch_arms_and_uniform_switches_simplify_to_goto() {
    // 1) Partial redundancy: arm 0 targets bb2 (same as otherwise), arm 1 targets bb1.
    //    Arm 0 should be pruned; SwitchInt remains with [(1, bb1)] -> otherwise: bb2.
    let mut partial_body = make_body(
        "partial_switch",
        1,
        vec![
            local_decl(i64_ty(), LocalKind::ReturnPlace),
            local_decl(i64_ty(), LocalKind::Arg),
        ],
        vec![
            BasicBlockData::new(
                vec![],
                Some(Terminator::new(TerminatorKind::SwitchInt {
                    discr: copy_local(1),
                    targets: SwitchTargets::new(
                        vec![(0, BasicBlockId(2)), (1, BasicBlockId(1))],
                        BasicBlockId(2),
                    ),
                })),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(0), Rvalue::Use(const_i64(10)))],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(0), Rvalue::Use(const_i64(20)))],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
        ],
    );
    validate(&partial_body).expect("valid partial switch body");
    let orig_partial = partial_body.clone();
    let simplified = simplify_switches(&mut partial_body);
    assert_eq!(simplified, 1);
    match &partial_body.basic_blocks[0].terminator.as_ref().unwrap().kind {
        TerminatorKind::SwitchInt { targets, .. } => {
            assert_eq!(targets.cases, vec![(1, BasicBlockId(1))]);
            assert_eq!(targets.otherwise, BasicBlockId(2));
        }
        other => panic!("expected SwitchInt, got {other:?}"),
    }
    for arg in [0, 1, 2] {
        assert_eq!(
            eval_single(&orig_partial, &[MirValue::Int(arg, IntTy::I64)]).unwrap(),
            eval_single(&partial_body, &[MirValue::Int(arg, IntTy::I64)]).unwrap()
        );
    }

    // 2) Uniform switch: all arms target bb1 == otherwise.
    //    Should convert to Goto { target: bb1 }.
    let uniform_body = make_body(
        "uniform_switch",
        1,
        vec![
            local_decl(i64_ty(), LocalKind::ReturnPlace),
            local_decl(i64_ty(), LocalKind::Arg),
        ],
        vec![
            BasicBlockData::new(
                vec![],
                Some(Terminator::new(TerminatorKind::SwitchInt {
                    discr: copy_local(1),
                    targets: SwitchTargets::new(
                        vec![(0, BasicBlockId(1)), (1, BasicBlockId(1))],
                        BasicBlockId(1),
                    ),
                })),
            ),
            BasicBlockData::new(
                vec![assign(LocalId(0), Rvalue::Use(const_i64(77)))],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
        ],
    );
    validate(&uniform_body).expect("valid uniform switch body");

    let mut opt_uniform = uniform_body.clone();
    let stats = optimize_body(&mut opt_uniform);
    assert!(stats.switches_simplified > 0);
    assert!(matches!(
        opt_uniform.basic_blocks[0].terminator.as_ref().unwrap().kind,
        TerminatorKind::Goto { target } if target == BasicBlockId(1)
    ));
    validate(&opt_uniform).expect("valid optimized uniform body");
    for arg in [0, 1, 9] {
        assert_eq!(
            eval_single(&uniform_body, &[MirValue::Int(arg, IntTy::I64)]).unwrap(),
            eval_single(&opt_uniform, &[MirValue::Int(arg, IntTy::I64)]).unwrap()
        );
    }
}
