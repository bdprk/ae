use ae_mir::{
    AggregateKind, AssertMessage, BasicBlockData, BasicBlockId, BinOp, Body, ConstValue,
    Constant, LocalDecl, LocalId, LocalKind, MirEvalError, MirValue, Mutability, Operand, Place,
    ProjectionElem, Rvalue, Statement, StatementKind, SwitchTargets, Terminator, TerminatorKind,
    eval_module, eval_module_with_limit,
};
use ae_ty::{DefId, IntTy, TyKind};

fn i64_ty() -> TyKind {
    TyKind::Int(IntTy::I64)
}

fn const_i64(v: i128) -> Operand {
    Operand::Constant(Constant::new(i64_ty(), ConstValue::Int(v)))
}

fn const_fn(def: DefId) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Fn(def.0 as usize),
        ConstValue::FnDef(def),
    ))
}

fn const_fn_name(name: &str) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::StrView,
        ConstValue::String(name.to_string()),
    ))
}

fn assign(local: LocalId, rvalue: Rvalue) -> Statement {
    Statement::new(StatementKind::Assign(Place::from_local(local), rvalue))
}

fn copy_local(id: u32) -> Operand {
    Operand::Copy(Place::from_local(LocalId(id)))
}

fn copy_field(id: u32, field: usize) -> Operand {
    Operand::Copy(Place::from_local(LocalId(id)).with_projection(vec![ProjectionElem::Field(field)]))
}

fn local_decl(ty: TyKind, kind: LocalKind) -> LocalDecl {
    let mutability = match kind {
        LocalKind::Arg => Mutability::Not,
        _ => Mutability::Mut,
    };
    LocalDecl::new(ty, mutability, kind)
}

fn build_fib_body(def: DefId) -> Body {
    // fn fib(n: i64) -> i64
    // _0: ret, _1: n, _2: cond (n <= 1), _3: n-1, _4: fib(n-1), _5: n-2, _6: fib(n-2)
    let mut body = Body::new("fib", 1);
    body.def = Some(def);
    body.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(TyKind::Bool, LocalKind::Temp),
        local_decl(i64_ty(), LocalKind::Temp),
        local_decl(i64_ty(), LocalKind::Temp),
        local_decl(i64_ty(), LocalKind::Temp),
        local_decl(i64_ty(), LocalKind::Temp),
    ];
    body.basic_blocks = vec![
        // bb0: _2 = _1 <= 1; if _2 -> bb1 else -> bb2
        BasicBlockData::new(
            vec![assign(
                LocalId(2),
                Rvalue::BinaryOp(BinOp::Le, copy_local(1), const_i64(1)),
            )],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: copy_local(2),
                targets: SwitchTargets::if_bool(BasicBlockId(1), BasicBlockId(2)),
            })),
        ),
        // bb1: _0 = _1; return
        BasicBlockData::new(
            vec![assign(LocalId(0), Rvalue::Use(copy_local(1)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        // bb2: _3 = _1 - 1; _4 = fib(_3) -> bb3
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
        // bb3: _5 = _1 - 2; _6 = fib(_5) -> bb4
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
        // bb4: _0 = _4 + _6; return
        BasicBlockData::new(
            vec![assign(
                LocalId(0),
                Rvalue::BinaryOp(BinOp::Add, copy_local(4), copy_local(6)),
            )],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];
    body
}

#[test]
fn recursive_fib_10_returns_55() {
    let fib = build_fib_body(DefId(1));
    let res = eval_module(&[fib], "fib", &[MirValue::i64(10)]).expect("fib(10) should succeed");
    assert_eq!(res, MirValue::i64(55));
}

#[test]
fn mutual_recursion_is_even_and_is_odd() {
    // is_even(n) -> if n == 0 { true } else { is_odd(n - 1) }
    // is_odd(n)  -> if n == 0 { false } else { is_even(n - 1) }
    let build_parity = |name: &str, self_def: DefId, other_def: DefId, base_val: bool| {
        let mut body = Body::new(name, 1);
        body.def = Some(self_def);
        body.locals = vec![
            local_decl(TyKind::Bool, LocalKind::ReturnPlace),
            local_decl(i64_ty(), LocalKind::Arg),
            local_decl(TyKind::Bool, LocalKind::Temp),
            local_decl(i64_ty(), LocalKind::Temp),
        ];
        body.basic_blocks = vec![
            BasicBlockData::new(
                vec![assign(
                    LocalId(2),
                    Rvalue::BinaryOp(BinOp::Eq, copy_local(1), const_i64(0)),
                )],
                Some(Terminator::new(TerminatorKind::SwitchInt {
                    discr: copy_local(2),
                    targets: SwitchTargets::if_bool(BasicBlockId(1), BasicBlockId(2)),
                })),
            ),
            BasicBlockData::new(
                vec![assign(
                    LocalId(0),
                    Rvalue::Use(Operand::Constant(Constant::new(
                        TyKind::Bool,
                        ConstValue::Bool(base_val),
                    ))),
                )],
                Some(Terminator::new(TerminatorKind::Return)),
            ),
            BasicBlockData::new(
                vec![assign(
                    LocalId(3),
                    Rvalue::BinaryOp(BinOp::Sub, copy_local(1), const_i64(1)),
                )],
                Some(Terminator::new(TerminatorKind::Call {
                    func: const_fn(other_def),
                    args: vec![copy_local(3)],
                    destination: Place::from_local(LocalId(0)),
                    target: Some(BasicBlockId(3)),
                })),
            ),
            BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
        ];
        body
    };

    let is_even = build_parity("is_even", DefId(10), DefId(11), true);
    let is_odd = build_parity("is_odd", DefId(11), DefId(10), false);
    let bodies = [is_even, is_odd];

    assert_eq!(
        eval_module(&bodies, "is_even", &[MirValue::i64(8)]).unwrap(),
        MirValue::Bool(true)
    );
    assert_eq!(
        eval_module(&bodies, "is_even", &[MirValue::i64(7)]).unwrap(),
        MirValue::Bool(false)
    );
    assert_eq!(
        eval_module(&bodies, "is_odd", &[MirValue::i64(7)]).unwrap(),
        MirValue::Bool(true)
    );
}

#[test]
fn passing_and_returning_structs_and_arrays_across_calls() {
    // callee: swap_pair(s: Struct(1), arr: [i64; 2]) -> [i64; 2]
    // reads s.0, s.1, arr[0], arr[1] and returns [s.1 + arr[0], s.0 + arr[1]]
    let struct_ty = TyKind::Struct(1);
    let arr_ty = TyKind::ArrayOf(2, 2);

    let mut callee = Body::new("combine", 2);
    callee.locals = vec![
        local_decl(arr_ty, LocalKind::ReturnPlace),
        local_decl(struct_ty, LocalKind::Arg),
        local_decl(arr_ty, LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Temp), // _3 = s.0
        local_decl(i64_ty(), LocalKind::Temp), // _4 = s.1
        local_decl(i64_ty(), LocalKind::Temp), // _5 = arr[0]
        local_decl(i64_ty(), LocalKind::Temp), // _6 = arr[1]
        local_decl(i64_ty(), LocalKind::Temp), // _7 = s.1 + arr[0]
        local_decl(i64_ty(), LocalKind::Temp), // _8 = s.0 + arr[1]
    ];
    callee.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(LocalId(3), Rvalue::Use(copy_field(1, 0))),
            assign(LocalId(4), Rvalue::Use(copy_field(1, 1))),
            assign(LocalId(5), Rvalue::Use(copy_field(2, 0))),
            assign(LocalId(6), Rvalue::Use(copy_field(2, 1))),
            assign(
                LocalId(7),
                Rvalue::BinaryOp(BinOp::Add, copy_local(4), copy_local(5)),
            ),
            assign(
                LocalId(8),
                Rvalue::BinaryOp(BinOp::Add, copy_local(3), copy_local(6)),
            ),
            assign(
                LocalId(0),
                Rvalue::Aggregate(
                    AggregateKind::Array(i64_ty(), 2),
                    vec![copy_local(7), copy_local(8)],
                ),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    // caller: main() -> i64
    // constructs struct { 10, 20 } and array [3, 4], calls "combine" by name, returns res[0] + res[1]
    let mut caller = Body::new("main", 0);
    caller.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(struct_ty, LocalKind::Temp),
        local_decl(arr_ty, LocalKind::Temp),
        local_decl(arr_ty, LocalKind::Temp),
        local_decl(i64_ty(), LocalKind::Temp),
        local_decl(i64_ty(), LocalKind::Temp),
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
                        vec![const_i64(3), const_i64(4)],
                    ),
                ),
            ],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn_name("combine"),
                args: vec![copy_local(1), copy_local(2)],
                destination: Place::from_local(LocalId(3)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(
            vec![
                assign(LocalId(4), Rvalue::Use(copy_field(3, 0))),
                assign(LocalId(5), Rvalue::Use(copy_field(3, 1))),
                assign(
                    LocalId(0),
                    Rvalue::BinaryOp(BinOp::Add, copy_local(4), copy_local(5)),
                ),
            ],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];

    let res = eval_module(&[caller, callee], "main", &[]).expect("struct/array call should pass");
    // (20 + 3) + (10 + 4) = 23 + 14 = 37
    assert_eq!(res, MirValue::i64(37));
}

#[test]
fn call_depth_limit_and_unknown_callee_return_structured_errors() {
    let fib = build_fib_body(DefId(1));
    let depth_err = eval_module_with_limit(&[fib], "fib", &[MirValue::i64(10)], 100_000, 4)
        .expect_err("fib(10) with depth limit 4 should fail");
    assert_eq!(depth_err, MirEvalError::CallDepthExceeded { limit: 4 });

    let mut bad_caller = Body::new("main", 0);
    bad_caller.locals = vec![local_decl(i64_ty(), LocalKind::ReturnPlace)];
    bad_caller.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(DefId(999)),
                args: vec![],
                destination: Place::from_local(LocalId(0)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
    ];
    let unknown_err = eval_module(&[bad_caller], "main", &[])
        .expect_err("calling unknown DefId should fail cleanly");
    assert_eq!(
        unknown_err,
        MirEvalError::UnknownFunction {
            block: BasicBlockId(0),
            name: "fn#999".to_string(),
        }
    );

    let missing_entry_err = eval_module(&[], "nonexistent", &[])
        .expect_err("missing entry function should fail cleanly");
    assert_eq!(
        missing_entry_err,
        MirEvalError::UnknownFunction {
            block: BasicBlockId::ENTRY,
            name: "nonexistent".to_string(),
        }
    );
}

#[test]
fn callee_traps_propagate_to_caller() {
    let build_caller = |callee_def: DefId| {
        let mut caller = Body::new("main", 0);
        caller.locals = vec![local_decl(i64_ty(), LocalKind::ReturnPlace)];
        caller.basic_blocks = vec![
            BasicBlockData::new(
                vec![],
                Some(Terminator::new(TerminatorKind::Call {
                    func: const_fn(callee_def),
                    args: vec![],
                    destination: Place::from_local(LocalId(0)),
                    target: Some(BasicBlockId(1)),
                })),
            ),
            BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
        ];
        caller
    };

    // Callee 1: AssertionFailed
    let mut assert_callee = Body::new("boom_assert", 0);
    assert_callee.def = Some(DefId(20));
    assert_callee.locals = vec![local_decl(i64_ty(), LocalKind::ReturnPlace)];
    assert_callee.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Assert {
                cond: Operand::Constant(Constant::new(TyKind::Bool, ConstValue::Bool(false))),
                expected: true,
                msg: AssertMessage::Custom("callee invariant violated".to_string()),
                target: BasicBlockId(1),
            })),
        ),
        BasicBlockData::new(
            vec![assign(LocalId(0), Rvalue::Use(const_i64(0)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];

    let assert_err = eval_module(&[build_caller(DefId(20)), assert_callee], "main", &[])
        .expect_err("callee assertion should propagate");
    assert_eq!(
        assert_err,
        MirEvalError::AssertionFailed {
            block: BasicBlockId(0),
            message: "callee invariant violated".to_string(),
        }
    );

    // Callee 2: DivisionByZero
    let mut div_callee = Body::new("boom_div", 0);
    div_callee.def = Some(DefId(21));
    div_callee.locals = vec![local_decl(i64_ty(), LocalKind::ReturnPlace)];
    div_callee.basic_blocks = vec![BasicBlockData::new(
        vec![assign(
            LocalId(0),
            Rvalue::BinaryOp(BinOp::Div, const_i64(10), const_i64(0)),
        )],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let div_err = eval_module(&[build_caller(DefId(21)), div_callee], "main", &[])
        .expect_err("callee division by zero should propagate");
    assert_eq!(
        div_err,
        MirEvalError::DivisionByZero {
            block: BasicBlockId(0),
        }
    );
}
