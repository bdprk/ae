use std::collections::BTreeMap;

use ae_mir::opt::{InlineStats, inline_small_leaf_functions};
use ae_mir::{
    BasicBlockData, BasicBlockId, BinOp, Body, BorrowKind, ConstValue, Constant, LocalDecl,
    LocalId, LocalKind, MirEvalError, MirValue, Mutability, Operand, Place, Rvalue, Statement,
    StatementKind, SwitchTargets, Terminator, TerminatorKind, eval_module, optimize_body,
    validate,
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

fn local_decl(ty: TyKind, kind: LocalKind) -> LocalDecl {
    let mutability = match kind {
        LocalKind::Arg => Mutability::Not,
        _ => Mutability::Mut,
    };
    LocalDecl::new(ty, mutability, kind)
}

fn build_square_body(def: DefId) -> Body {
    let mut body = Body::new("square", 1);
    body.def = Some(def);
    body.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![assign(
            LocalId(0),
            Rvalue::BinaryOp(BinOp::Mul, copy_local(1), copy_local(1)),
        )],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    body
}

fn build_add_bias_body(def: DefId) -> Body {
    let mut body = Body::new("add_bias", 2);
    body.def = Some(def);
    body.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                LocalId(3),
                Rvalue::BinaryOp(BinOp::Add, copy_local(1), copy_local(2)),
            ),
            assign(
                LocalId(0),
                Rvalue::BinaryOp(BinOp::Add, copy_local(3), const_i64(7)),
            ),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    body
}

fn build_caller_body(square_def: DefId) -> Body {
    // fn caller(x: i64, y: i64) -> i64 { add_bias(square(x), y) }
    let mut body = Body::new("caller", 2);
    body.def = Some(DefId(100));
    body.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Temp),
        local_decl(i64_ty(), LocalKind::Temp),
    ];
    body.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(square_def),
                args: vec![copy_local(1)],
                destination: Place::from_local(LocalId(3)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn_name("add_bias"),
                args: vec![copy_local(3), copy_local(2)],
                destination: Place::from_local(LocalId(4)),
                target: Some(BasicBlockId(2)),
            })),
        ),
        BasicBlockData::new(
            vec![assign(LocalId(0), Rvalue::Use(copy_local(4)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];
    body
}

#[test]
fn inlines_small_leaf_helpers_and_preserves_eval_and_validation() {
    let square = build_square_body(DefId(1));
    let add_bias = build_add_bias_body(DefId(2));
    let caller = build_caller_body(DefId(1));

    let mut bodies = BTreeMap::new();
    bodies.insert(square.name.clone(), square);
    bodies.insert(add_bias.name.clone(), add_bias);
    bodies.insert(caller.name.clone(), caller);

    let before_vec: Vec<Body> = bodies.values().cloned().collect();
    let stats: InlineStats = inline_small_leaf_functions(&mut bodies);
    assert_eq!(stats.calls_inlined, 2);

    let caller_after = bodies.get_mut("caller").expect("caller present");
    validate(caller_after).expect("inlined caller should validate");
    optimize_body(caller_after);
    validate(caller_after).expect("optimized inlined caller should validate");

    let after_vec: Vec<Body> = bodies.values().cloned().collect();
    for (x, y) in [(0, 0), (3, 4), (-5, 10), (12, -3)] {
        let args = [MirValue::i64(x), MirValue::i64(y)];
        let before = eval_module(&before_vec, "caller", &args).expect("before eval");
        let after = eval_module(&after_vec, "caller", &args).expect("after eval");
        assert_eq!(before, after, "mismatch for ({x}, {y})");
        assert_eq!(after, MirValue::i64(x * x + y + 7));
    }
}

#[test]
fn recursive_multiblock_and_ref_callees_are_not_inlined() {
    // Self-recursive single-block function
    let mut self_rec = Body::new("self_rec", 1);
    self_rec.def = Some(DefId(10));
    self_rec.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
    ];
    self_rec.basic_blocks = vec![BasicBlockData::new(
        vec![],
        Some(Terminator::new(TerminatorKind::Call {
            func: const_fn(DefId(10)),
            args: vec![copy_local(1)],
            destination: Place::from_local(LocalId(0)),
            target: Some(BasicBlockId(1)),
        })),
    ),
    BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return)))];

    // Multi-block non-recursive callee
    let mut multi_bb = Body::new("multi_bb", 1);
    multi_bb.def = Some(DefId(11));
    multi_bb.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
    ];
    multi_bb.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: copy_local(1),
                targets: SwitchTargets::if_bool(BasicBlockId(1), BasicBlockId(2)),
            })),
        ),
        BasicBlockData::new(
            vec![assign(LocalId(0), Rvalue::Use(const_i64(1)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
        BasicBlockData::new(
            vec![assign(LocalId(0), Rvalue::Use(const_i64(0)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];

    // Single-block callee containing Rvalue::Ref
    let mut ref_callee = Body::new("ref_callee", 1);
    ref_callee.def = Some(DefId(12));
    ref_callee.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(TyKind::Shared(0), LocalKind::Temp),
    ];
    ref_callee.basic_blocks = vec![BasicBlockData::new(
        vec![
            assign(
                LocalId(2),
                Rvalue::Ref {
                    borrow_kind: BorrowKind::Shared,
                    place: Place::from_local(LocalId(1)),
                },
            ),
            assign(LocalId(0), Rvalue::Use(copy_local(1))),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    // Caller calling multi_bb and ref_callee
    let mut caller = Body::new("main", 1);
    caller.def = Some(DefId(13));
    caller.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Temp),
        local_decl(i64_ty(), LocalKind::Temp),
    ];
    caller.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(DefId(11)),
                args: vec![copy_local(1)],
                destination: Place::from_local(LocalId(2)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(DefId(12)),
                args: vec![copy_local(2)],
                destination: Place::from_local(LocalId(3)),
                target: Some(BasicBlockId(2)),
            })),
        ),
        BasicBlockData::new(
            vec![assign(LocalId(0), Rvalue::Use(copy_local(3)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];

    let mut bodies = BTreeMap::new();
    bodies.insert(self_rec.name.clone(), self_rec);
    bodies.insert(multi_bb.name.clone(), multi_bb);
    bodies.insert(ref_callee.name.clone(), ref_callee);
    bodies.insert(caller.name.clone(), caller);

    let stats = inline_small_leaf_functions(&mut bodies);
    assert_eq!(stats.calls_inlined, 0);
}

#[test]
fn trapping_leaf_callees_preserve_exact_trap_outcome_after_inlining() {
    // Leaf callee that can divide by zero or overflow
    let mut div_one = Body::new("div_one", 1);
    div_one.def = Some(DefId(20));
    div_one.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
    ];
    div_one.basic_blocks = vec![BasicBlockData::new(
        vec![assign(
            LocalId(0),
            Rvalue::BinaryOp(BinOp::Div, const_i64(100), copy_local(1)),
        )],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let mut add_one = Body::new("add_one", 1);
    add_one.def = Some(DefId(21));
    add_one.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
    ];
    add_one.basic_blocks = vec![BasicBlockData::new(
        vec![assign(
            LocalId(0),
            Rvalue::BinaryOp(BinOp::Add, copy_local(1), const_i64(1)),
        )],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let mut caller = Body::new("trap_caller", 2);
    caller.def = Some(DefId(22));
    caller.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Temp),
        local_decl(i64_ty(), LocalKind::Temp),
    ];
    caller.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(DefId(20)),
                args: vec![copy_local(1)],
                destination: Place::from_local(LocalId(3)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(DefId(21)),
                args: vec![copy_local(2)],
                destination: Place::from_local(LocalId(4)),
                target: Some(BasicBlockId(2)),
            })),
        ),
        BasicBlockData::new(
            vec![assign(
                LocalId(0),
                Rvalue::BinaryOp(BinOp::Add, copy_local(3), copy_local(4)),
            )],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];

    let mut bodies = BTreeMap::new();
    bodies.insert(div_one.name.clone(), div_one);
    bodies.insert(add_one.name.clone(), add_one);
    bodies.insert(caller.name.clone(), caller);

    let before_vec: Vec<Body> = bodies.values().cloned().collect();
    let stats = inline_small_leaf_functions(&mut bodies);
    assert_eq!(stats.calls_inlined, 2);

    let caller_after = bodies.get_mut("trap_caller").expect("trap_caller present");
    validate(caller_after).expect("inlined trap_caller should validate");
    optimize_body(caller_after);
    validate(caller_after).expect("optimized inlined trap_caller should validate");
    let after_vec: Vec<Body> = bodies.values().cloned().collect();

    // Normal case
    let ok_before = eval_module(&before_vec, "trap_caller", &[MirValue::i64(5), MirValue::i64(10)]);
    let ok_after = eval_module(&after_vec, "trap_caller", &[MirValue::i64(5), MirValue::i64(10)]);
    assert_eq!(ok_before, ok_after);

    // Division by zero trap
    let div_before = eval_module(&before_vec, "trap_caller", &[MirValue::i64(0), MirValue::i64(10)]);
    let div_after = eval_module(&after_vec, "trap_caller", &[MirValue::i64(0), MirValue::i64(10)]);
    assert!(matches!(div_before, Err(MirEvalError::DivisionByZero { .. })));
    assert!(matches!(div_after, Err(MirEvalError::DivisionByZero { .. })));

    // Integer overflow trap
    let ov_before = eval_module(
        &before_vec,
        "trap_caller",
        &[MirValue::i64(2), MirValue::i64(i64::MAX)],
    );
    let ov_after = eval_module(
        &after_vec,
        "trap_caller",
        &[MirValue::i64(2), MirValue::i64(i64::MAX)],
    );
    assert!(matches!(ov_before, Err(MirEvalError::IntegerOverflow { .. })));
    assert!(matches!(ov_after, Err(MirEvalError::IntegerOverflow { .. })));
}
