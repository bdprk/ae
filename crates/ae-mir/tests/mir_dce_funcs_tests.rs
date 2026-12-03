use std::collections::BTreeMap;

use ae_mir::opt::{PruneStats, inline_small_leaf_functions, prune_unreachable_functions};
use ae_mir::{
    AggregateKind, BasicBlockData, BasicBlockId, BinOp, Body, ConstValue, Constant, LocalDecl,
    LocalId, LocalKind, MirValue, Mutability, Operand, Place, Rvalue, Statement, StatementKind,
    Terminator, TerminatorKind, eval_module, optimize_body, validate,
};
use ae_ty::{DefId, IntTy, TyKind};

fn i64_ty() -> TyKind {
    TyKind::Int(IntTy::I64)
}

fn fn_ty(def: DefId) -> TyKind {
    TyKind::Fn(def.0 as usize)
}

fn const_i64(v: i128) -> Operand {
    Operand::Constant(Constant::new(i64_ty(), ConstValue::Int(v)))
}

fn const_fn(def: DefId) -> Operand {
    Operand::Constant(Constant::new(fn_ty(def), ConstValue::FnDef(def)))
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

fn build_main_calling_helpers(square_def: DefId) -> Body {
    let mut body = Body::new("main", 2);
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

fn build_mutual_helper(name: &str, self_def: DefId, peer_def: DefId) -> Body {
    let mut body = Body::new(name, 1);
    body.def = Some(self_def);
    body.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Temp),
    ];
    body.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(peer_def),
                args: vec![copy_local(1)],
                destination: Place::from_local(LocalId(2)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(
            vec![assign(LocalId(0), Rvalue::Use(copy_local(2)))],
            Some(Terminator::new(TerminatorKind::Return)),
        ),
    ];
    body
}

#[test]
fn prunes_inlined_helpers_while_preserving_validation_and_eval() {
    let square = build_square_body(DefId(1));
    let add_bias = build_add_bias_body(DefId(2));
    let main_fn = build_main_calling_helpers(DefId(1));

    let mut bodies = BTreeMap::new();
    bodies.insert(square.name.clone(), square);
    bodies.insert(add_bias.name.clone(), add_bias);
    bodies.insert(main_fn.name.clone(), main_fn);

    let before_vec: Vec<Body> = bodies.values().cloned().collect();

    let inline_stats = inline_small_leaf_functions(&mut bodies);
    assert_eq!(inline_stats.calls_inlined, 2);

    let main_after = bodies.get_mut("main").expect("main present");
    optimize_body(main_after);
    validate(main_after).expect("main should validate after inlining and opt");

    let prune_stats = prune_unreachable_functions(&mut bodies, &["main"]);
    assert_eq!(
        prune_stats,
        PruneStats {
            functions_kept: 1,
            functions_removed: 2,
        }
    );
    assert!(bodies.contains_key("main"));
    assert!(!bodies.contains_key("square"));
    assert!(!bodies.contains_key("add_bias"));

    for body in bodies.values() {
        validate(body).expect("kept body should validate");
    }

    let after_vec: Vec<Body> = bodies.values().cloned().collect();
    for (x, y) in [(0, 0), (3, 4), (-5, 10), (12, -3)] {
        let args = [MirValue::i64(x), MirValue::i64(y)];
        let before = eval_module(&before_vec, "main", &args).expect("before eval");
        let after = eval_module(&after_vec, "main", &args).expect("after eval");
        assert_eq!(before, after, "mismatch for ({x}, {y})");
        assert_eq!(after, MirValue::i64(x * x + y + 7));
    }
}

#[test]
fn preserves_transitive_calls_and_fn_pointer_references() {
    // leaf_via_ptr(x) -> x + 1 (only referenced via ConstValue::FnDef in an aggregate/arg)
    let mut leaf_via_ptr = Body::new("leaf_via_ptr", 1);
    leaf_via_ptr.def = Some(DefId(20));
    leaf_via_ptr.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
    ];
    leaf_via_ptr.basic_blocks = vec![BasicBlockData::new(
        vec![assign(
            LocalId(0),
            Rvalue::BinaryOp(BinOp::Add, copy_local(1), const_i64(1)),
        )],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    // indirect_caller(fn_ptr, x) -> fn_ptr(x)
    let mut indirect_caller = Body::new("indirect_caller", 2);
    indirect_caller.def = Some(DefId(21));
    indirect_caller.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(fn_ty(DefId(20)), LocalKind::Arg),
        local_decl(i64_ty(), LocalKind::Arg),
    ];
    indirect_caller.basic_blocks = vec![
        BasicBlockData::new(
            vec![],
            Some(Terminator::new(TerminatorKind::Call {
                func: copy_local(1),
                args: vec![copy_local(2)],
                destination: Place::from_local(LocalId(0)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
    ];

    // transitive_mid(x) -> indirect_caller(leaf_via_ptr, x)
    let mut transitive_mid = Body::new("transitive_mid", 1);
    transitive_mid.def = Some(DefId(22));
    transitive_mid.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(fn_ty(DefId(20)), LocalKind::Temp),
    ];
    transitive_mid.basic_blocks = vec![
        BasicBlockData::new(
            vec![assign(LocalId(2), Rvalue::Use(const_fn(DefId(20))))],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(DefId(21)),
                args: vec![copy_local(2), copy_local(1)],
                destination: Place::from_local(LocalId(0)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
    ];

    // aggregate_ref_only() stores ConstValue::FnDef(DefId(24)) in an aggregate
    let mut agg_target = Body::new("agg_target", 0);
    agg_target.def = Some(DefId(24));
    agg_target.locals = vec![local_decl(i64_ty(), LocalKind::ReturnPlace)];
    agg_target.basic_blocks = vec![BasicBlockData::new(
        vec![assign(LocalId(0), Rvalue::Use(const_i64(99)))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    // root(x) -> calls transitive_mid(x) and builds aggregate referencing agg_target
    let mut root = Body::new("root", 1);
    root.def = Some(DefId(23));
    root.locals = vec![
        local_decl(i64_ty(), LocalKind::ReturnPlace),
        local_decl(i64_ty(), LocalKind::Arg),
        local_decl(TyKind::Struct(0), LocalKind::Temp),
    ];
    root.basic_blocks = vec![
        BasicBlockData::new(
            vec![assign(
                LocalId(2),
                Rvalue::Aggregate(AggregateKind::Struct(0), vec![const_fn(DefId(24))]),
            )],
            Some(Terminator::new(TerminatorKind::Call {
                func: const_fn(DefId(22)),
                args: vec![copy_local(1)],
                destination: Place::from_local(LocalId(0)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(vec![], Some(Terminator::new(TerminatorKind::Return))),
    ];

    let mut bodies = BTreeMap::new();
    for b in [
        leaf_via_ptr,
        indirect_caller,
        transitive_mid,
        agg_target,
        root,
    ] {
        bodies.insert(b.name.clone(), b);
    }

    let before_vec: Vec<Body> = bodies.values().cloned().collect();
    let stats = prune_unreachable_functions(&mut bodies, &["root"]);
    assert_eq!(
        stats,
        PruneStats {
            functions_kept: 5,
            functions_removed: 0,
        }
    );

    let after_vec: Vec<Body> = bodies.values().cloned().collect();
    let before = eval_module(&before_vec, "root", &[MirValue::i64(41)]).expect("before eval");
    let after = eval_module(&after_vec, "root", &[MirValue::i64(41)]).expect("after eval");
    assert_eq!(before, MirValue::i64(42));
    assert_eq!(before, after);
}

#[test]
fn removes_unreachable_mutually_recursive_islands() {
    let root = build_square_body(DefId(1));
    let island_a = build_mutual_helper("island_a", DefId(30), DefId(31));
    let island_b = build_mutual_helper("island_b", DefId(31), DefId(30));
    let self_rec = build_mutual_helper("self_rec", DefId(32), DefId(32));

    let mut bodies = BTreeMap::new();
    for b in [root, island_a, island_b, self_rec] {
        bodies.insert(b.name.clone(), b);
    }

    let stats = prune_unreachable_functions(&mut bodies, &["square", "nonexistent_root"]);
    assert_eq!(
        stats,
        PruneStats {
            functions_kept: 1,
            functions_removed: 3,
        }
    );
    assert!(bodies.contains_key("square"));
    assert!(!bodies.contains_key("island_a"));
    assert!(!bodies.contains_key("island_b"));
    assert!(!bodies.contains_key("self_rec"));
}

#[test]
fn handles_empty_module_gracefully() {
    let mut bodies = BTreeMap::new();
    let stats = prune_unreachable_functions(&mut bodies, &["main"]);
    assert_eq!(stats, PruneStats::default());
}
