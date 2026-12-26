use ae_mir::{
    AggregateKind, BasicBlockData, BasicBlockId, BinOp, Body, BorrowKind, ConstFloat, ConstValue,
    Constant, LocalDecl, LocalId, LocalKind, MirEvalError, MirValue, Mutability, Operand, Place,
    ProjectionElem, Rvalue, Statement, StatementKind, SwitchTargets, Terminator, TerminatorKind,
    UnOp, check_body, eval_module, eval_module_with_limit, optimize_body, validate,
};
use ae_ty::{DefId, FloatTy, IntTy, TyKind};

fn i64_ty() -> TyKind {
    TyKind::Int(IntTy::I64)
}

fn i8_ty() -> TyKind {
    TyKind::Int(IntTy::I8)
}

fn f64_ty() -> TyKind {
    TyKind::Float(FloatTy::F64)
}

fn const_i64(v: i128) -> Operand {
    Operand::Constant(Constant::new(i64_ty(), ConstValue::Int(v)))
}

fn const_i8(v: i128) -> Operand {
    Operand::Constant(Constant::new(i8_ty(), ConstValue::Int(v)))
}

fn const_f64(v: f64) -> Operand {
    Operand::Constant(Constant::new(
        f64_ty(),
        ConstValue::Float(ConstFloat::from_f64(v)),
    ))
}

fn const_fn(def: DefId) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Fn(def.0 as usize),
        ConstValue::FnDef(def),
    ))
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

fn optimize_module(bodies: &[Body]) -> (Vec<Body>, usize, usize) {
    let mut optimized = bodies.to_vec();
    let mut algebraic = 0usize;
    let mut cse = 0usize;
    for body in &mut optimized {
        validate(body).expect("valid before optimize_body");
        let stats = optimize_body(body);
        validate(body).expect("valid after optimize_body");
        algebraic += stats.algebraic_simplified;
        cse += stats.cse_eliminated;
    }
    (optimized, algebraic, cse)
}

fn build_fib_with_identities(def: DefId) -> Body {
    // fn fib(n: i64) -> i64 with redundant algebraic identities (+ 0, * 1)
    let mut body = Body::new("fib", 1);
    body.def = Some(def);
    body.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace), // _0
        local_decl(i64_ty(), LocalKind::Arg),         // _1: n
        local_decl(TyKind::Bool, LocalKind::Temp),    // _2: n <= 1
        local_decl(i64_ty(), LocalKind::Temp),        // _3: n - 1
        local_decl(i64_ty(), LocalKind::Temp),        // _4: fib(n - 1)
        local_decl(i64_ty(), LocalKind::Temp),        // _5: n - 2
        local_decl(i64_ty(), LocalKind::Temp),        // _6: fib(n - 2)
        local_decl(i64_ty(), LocalKind::Temp),        // _7: n + 0
        local_decl(i64_ty(), LocalKind::Temp),        // _8: _4 * 1
    ];
    body.basic_blocks = vec![
        BasicBlockData::new(
            vec![
                assign(
                    LocalId(7),
                    Rvalue::BinaryOp(BinOp::Add, copy_local(1), const_i64(0)),
                ),
                assign(
                    LocalId(2),
                    Rvalue::BinaryOp(BinOp::Le, copy_local(7), const_i64(1)),
                ),
            ],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: copy_local(2),
                targets: SwitchTargets::if_bool(BasicBlockId(1), BasicBlockId(2)),
            })),
        ),
        BasicBlockData::new(
            vec![assign(LocalId(0), Rvalue::Use(copy_local(7)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        BasicBlockData::new(
            vec![assign(
                LocalId(3),
                Rvalue::BinaryOp(BinOp::Sub, copy_local(1), const_i64(1)),
            )],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(def),
                args: vec![copy_local(3)],
                destination: Place::from_local(LocalId(4)),
                target: Some(BasicBlockId(3)),
            })),
        ),
        BasicBlockData::new(
            vec![assign(
                LocalId(5),
                Rvalue::BinaryOp(BinOp::Sub, copy_local(1), const_i64(2)),
            )],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(def),
                args: vec![copy_local(5)],
                destination: Place::from_local(LocalId(6)),
                target: Some(BasicBlockId(4)),
            })),
        ),
        BasicBlockData::new(
            vec![
                assign(
                    LocalId(8),
                    Rvalue::BinaryOp(BinOp::Mul, copy_local(4), const_i64(1)),
                ),
                assign(
                    LocalId(0),
                    Rvalue::BinaryOp(BinOp::Add, copy_local(8), copy_local(6)),
                ),
            ],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];
    body
}

fn build_gcd(def: DefId) -> Body {
    // fn gcd(a: i64, b: i64) -> i64
    let mut body = Body::new("gcd", 2);
    body.def = Some(def);
    body.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace), // _0
        local_decl(i64_ty(), LocalKind::Arg),         // _1: a
        local_decl(i64_ty(), LocalKind::Arg),         // _2: b
        local_decl(TyKind::Bool, LocalKind::Temp),    // _3: b == 0
        local_decl(i64_ty(), LocalKind::Temp),        // _4: a % b
    ];
    body.basic_blocks = vec![
        BasicBlockData::new(
            vec![assign(
                LocalId(3),
                Rvalue::BinaryOp(BinOp::Eq, copy_local(2), const_i64(0)),
            )],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: copy_local(3),
                targets: SwitchTargets::if_bool(BasicBlockId(1), BasicBlockId(2)),
            })),
        ),
        BasicBlockData::new(
            vec![assign(LocalId(0), Rvalue::Use(copy_local(1)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        BasicBlockData::new(
            vec![assign(
                LocalId(4),
                Rvalue::BinaryOp(BinOp::Rem, copy_local(1), copy_local(2)),
            )],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(def),
                args: vec![copy_local(2), copy_local(4)],
                destination: Place::from_local(LocalId(0)),
                target: Some(BasicBlockId(3)),
            })),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
    ];
    body
}

#[test]
fn recursive_fib_and_gcd_equivalence() {
    // main(n, a, b) -> fib(n) + gcd(a, b)
    let fib_def = DefId(1);
    let gcd_def = DefId(2);
    let main_def = DefId(3);

    let mut main_body = Body::new("main", 3);
    main_body.def = Some(main_def);
    main_body.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Temp),
        local_decl(i64_ty(), LocalKind::Temp),
    ];
    main_body.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(fib_def),
                args: vec![copy_local(1)],
                destination: Place::from_local(LocalId(4)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(gcd_def),
                args: vec![copy_local(2), copy_local(3)],
                destination: Place::from_local(LocalId(5)),
                target: Some(BasicBlockId(2)),
            })),
        ),
        BasicBlockData::new(
            vec![assign(
                LocalId(0),
                Rvalue::BinaryOp(BinOp::Add, copy_local(4), copy_local(5)),
            )],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];

    let before = vec![build_fib_with_identities(fib_def), build_gcd(gcd_def), main_body];
    let (after, algebraic, _) = optimize_module(&before);
    assert!(algebraic >= 2, "expected algebraic simplifications in fib");

    let args = [MirValue::i64(9), MirValue::i64(48), MirValue::i64(18)];
    let before_res = eval_module_with_limit(&before, "main", &args, 50_000, 64);
    let after_res = eval_module_with_limit(&after, "main", &args, 50_000, 64);
    assert_eq!(before_res, Ok(MirValue::i64(34 + 6)));
    assert_eq!(before_res, after_res);
}

#[test]
fn loop_with_redundant_pure_computations_fires_cse_and_preserves_eval() {
    // loop_sum(n, k) -> sum_{i=0..n-1} ((i + k) + (k + i)) ^ ((i & i) - (i & i))
    // Inside the loop body:
    //   _4 = _3 + _2          (i + k)
    //   _5 = _2 + _3          (k + i) -> commutative CSE to copy _4!
    //   _6 = _3 & _3          -> algebraic i & i -> i
    //   _7 = _3 ^ _3          -> algebraic i ^ i -> 0
    //   _8 = (_4 + _5) + _7   -> + 0 simplified
    let mut body = Body::new("loop_sum", 2);
    body.def = Some(DefId(10));
    body.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace), // _0
        local_decl(i64_ty(), LocalKind::Arg),         // _1: n
        local_decl(i64_ty(), LocalKind::Arg),         // _2: k
        local_decl(i64_ty(), LocalKind::Temp),        // _3: i
        local_decl(i64_ty(), LocalKind::Temp),        // _4: i + k
        local_decl(i64_ty(), LocalKind::Temp),        // _5: k + i
        local_decl(i64_ty(), LocalKind::Temp),        // _6: i & i
        local_decl(i64_ty(), LocalKind::Temp),        // _7: i ^ i
        local_decl(i64_ty(), LocalKind::Temp),        // _8: acc
        local_decl(TyKind::Bool, LocalKind::Temp),    // _9: i < n
        local_decl(i64_ty(), LocalKind::Temp),        // _10: step
    ];
    body.basic_blocks = vec![
        // bb0: init acc = 0, i = 0 -> bb1
        BasicBlockData::new(
            vec![
                assign(LocalId(8), Rvalue::Use(const_i64(0))),
                assign(LocalId(3), Rvalue::Use(const_i64(0))),
            ],
            Some(Terminator::new(TerminatorKind::Goto {
                target: BasicBlockId(1),
            })),
        ),
        // bb1: _9 = i < n; branch bb2 else bb3
        BasicBlockData::new(
            vec![assign(
                LocalId(9),
                Rvalue::BinaryOp(BinOp::Lt, copy_local(3), copy_local(1)),
            )],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: copy_local(9),
                targets: SwitchTargets::if_bool(BasicBlockId(2), BasicBlockId(3)),
            })),
        ),
        // bb2: redundant computations in loop body -> bb1
        BasicBlockData::new(
            vec![
                assign(
                    LocalId(4),
                    Rvalue::BinaryOp(BinOp::Add, copy_local(3), copy_local(2)),
                ),
                assign(
                    LocalId(5),
                    Rvalue::BinaryOp(BinOp::Add, copy_local(2), copy_local(3)),
                ),
                assign(
                    LocalId(6),
                    Rvalue::BinaryOp(BinOp::BitAnd, copy_local(3), copy_local(3)),
                ),
                assign(
                    LocalId(7),
                    Rvalue::BinaryOp(BinOp::BitXor, copy_local(3), copy_local(3)),
                ),
                assign(
                    LocalId(10),
                    Rvalue::BinaryOp(BinOp::Add, copy_local(4), copy_local(5)),
                ),
                assign(
                    LocalId(10),
                    Rvalue::BinaryOp(BinOp::Add, copy_local(10), copy_local(7)),
                ),
                assign(
                    LocalId(8),
                    Rvalue::BinaryOp(BinOp::Add, copy_local(8), copy_local(10)),
                ),
                assign(
                    LocalId(3),
                    Rvalue::BinaryOp(BinOp::Add, copy_local(6), const_i64(1)),
                ),
            ],
            Some(Terminator::new(TerminatorKind::Goto {
                target: BasicBlockId(1),
            })),
        ),
        // bb3: _0 = acc; return
        BasicBlockData::new(
            vec![assign(LocalId(0), Rvalue::Use(copy_local(8)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];

    let before = vec![body];
    let (after, algebraic, cse) = optimize_module(&before);
    assert!(cse >= 1, "expected CSE to fire on k + i, got {cse}");
    assert!(
        algebraic >= 2,
        "expected algebraic simplifications on i & i and i ^ i, got {algebraic}"
    );

    for (n, k) in [(0, 5), (1, 7), (6, 3)] {
        let args = [MirValue::i64(n), MirValue::i64(k)];
        let b = eval_module(&before, "loop_sum", &args);
        let a = eval_module(&after, "loop_sum", &args);
        assert_eq!(b, a, "mismatch for n={n}, k={k}");
    }
}

#[path = "mir_opt_equiv_tests/aggregates.rs"]
mod aggregates;
