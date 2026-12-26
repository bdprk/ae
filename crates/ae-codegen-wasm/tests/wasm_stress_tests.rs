#![forbid(unsafe_code)]

use std::error::Error;

use ae_codegen_wasm::{
    DEFAULT_DATA_BASE, StaticDataPool, WASM_TARGET, WasmCodegenError, WasmEmitError,
    WasmEmitOptions, attach_static_data, emit_wasm_checked, emit_wasm_checked_with_options,
    emit_wat_with_options, encode_module, format_wat, lower_module_with_options,
    validate_wasm_binary,
};
use ae_layout::{enum_layout, layout_of};
use ae_mir::{
    AggregateKind, BasicBlockData, BasicBlockId, BinOp, Body, ConstFloat, ConstValue, Constant,
    LocalDecl, LocalId, LocalKind, Mutability, Operand, Place, ProjectionElem, Rvalue, Statement,
    StatementKind, SwitchTargets, Terminator, TerminatorKind,
};
use ae_ty::{DefId, FloatTy, IntTy, TyKind, TypeInterner};

fn local(ty: TyKind, kind: LocalKind) -> LocalDecl {
    LocalDecl::new(ty, Mutability::Mut, kind)
}

fn const_i16(v: i16) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Int(IntTy::I16),
        ConstValue::Int(i128::from(v)),
    ))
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

fn const_f64(v: f64) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Float(FloatTy::F64),
        ConstValue::Float(ConstFloat::from_f64(v)),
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

fn deep_loop_and_switch_leaf(def_id: u32) -> Body {
    // 3-level nested loop (i in 0..n, j in 0..3, k in 0..2) with a 6-way SwitchInt on (i + j + k) & 7.
    let mut body = Body::new("stage_0", 1);
    body.def = Some(DefId(def_id));
    body.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace), // 0: ret
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),         // 1: n
        local(TyKind::Int(IntTy::I32), LocalKind::Var),         // 2: acc
        local(TyKind::Int(IntTy::I32), LocalKind::Var),         // 3: i
        local(TyKind::Int(IntTy::I32), LocalKind::Var),         // 4: j
        local(TyKind::Int(IntTy::I32), LocalKind::Var),         // 5: k
        local(TyKind::Bool, LocalKind::Temp),                   // 6: cond
        local(TyKind::Int(IntTy::I32), LocalKind::Temp),        // 7: sum
        local(TyKind::Int(IntTy::I32), LocalKind::Temp),        // 8: tag
    ];

    let goto = |t: u32| {
        Some(Terminator::new(TerminatorKind::Goto {
            target: BasicBlockId(t),
        }))
    };

    body.basic_blocks = vec![
        // bb0: init acc=0, i=0 -> bb1
        BasicBlockData::new(
            vec![
                assign(2, Rvalue::Use(const_i32(0))),
                assign(3, Rvalue::Use(const_i32(0))),
            ],
            goto(1),
        ),
        // bb1: outer header i < n -> bb2 else bb14
        BasicBlockData::new(
            vec![assign(
                6,
                Rvalue::BinaryOp(
                    BinOp::Lt,
                    Operand::Copy(Place::from_local(LocalId(3))),
                    Operand::Copy(Place::from_local(LocalId(1))),
                ),
            )],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(6))),
                targets: SwitchTargets::new(vec![(1, BasicBlockId(2))], BasicBlockId(14)),
            })),
        ),
        // bb2: init j=0 -> bb3
        BasicBlockData::new(vec![assign(4, Rvalue::Use(const_i32(0)))], goto(3)),
        // bb3: mid header j < 3 -> bb4 else bb13
        BasicBlockData::new(
            vec![assign(
                6,
                Rvalue::BinaryOp(
                    BinOp::Lt,
                    Operand::Copy(Place::from_local(LocalId(4))),
                    const_i32(3),
                ),
            )],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(6))),
                targets: SwitchTargets::new(vec![(1, BasicBlockId(4))], BasicBlockId(13)),
            })),
        ),
        // bb4: init k=0 -> bb5
        BasicBlockData::new(vec![assign(5, Rvalue::Use(const_i32(0)))], goto(5)),
        // bb5: inner header k < 2 -> bb6 else bb12
        BasicBlockData::new(
            vec![assign(
                6,
                Rvalue::BinaryOp(
                    BinOp::Lt,
                    Operand::Copy(Place::from_local(LocalId(5))),
                    const_i32(2),
                ),
            )],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(6))),
                targets: SwitchTargets::new(vec![(1, BasicBlockId(6))], BasicBlockId(12)),
            })),
        ),
        // bb6: tag = (i + j + k) & 7, 6-way SwitchInt -> bb7..bb11 or bb11
        BasicBlockData::new(
            vec![
                assign(
                    7,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(3))),
                        Operand::Copy(Place::from_local(LocalId(4))),
                    ),
                ),
                assign(
                    7,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(7))),
                        Operand::Copy(Place::from_local(LocalId(5))),
                    ),
                ),
                assign(
                    8,
                    Rvalue::BinaryOp(
                        BinOp::BitAnd,
                        Operand::Copy(Place::from_local(LocalId(7))),
                        const_i32(7),
                    ),
                ),
            ],
            Some(Terminator::new(TerminatorKind::SwitchInt {
                discr: Operand::Copy(Place::from_local(LocalId(8))),
                targets: SwitchTargets::new(
                    vec![
                        (0, BasicBlockId(7)),
                        (1, BasicBlockId(8)),
                        (2, BasicBlockId(9)),
                        (3, BasicBlockId(10)),
                        (4, BasicBlockId(11)),
                    ],
                    BasicBlockId(11),
                ),
            })),
        ),
        // bb7..bb11: branch arms -> k += 1 -> bb5
        BasicBlockData::new(
            vec![
                assign(
                    2,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(2))),
                        const_i32(1),
                    ),
                ),
                assign(
                    5,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(5))),
                        const_i32(1),
                    ),
                ),
            ],
            goto(5),
        ),
        BasicBlockData::new(
            vec![
                assign(
                    2,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(2))),
                        const_i32(3),
                    ),
                ),
                assign(
                    5,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(5))),
                        const_i32(1),
                    ),
                ),
            ],
            goto(5),
        ),
        BasicBlockData::new(
            vec![
                assign(
                    2,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(2))),
                        const_i32(5),
                    ),
                ),
                assign(
                    5,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(5))),
                        const_i32(1),
                    ),
                ),
            ],
            goto(5),
        ),
        BasicBlockData::new(
            vec![
                assign(
                    2,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(2))),
                        const_i32(7),
                    ),
                ),
                assign(
                    5,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(5))),
                        const_i32(1),
                    ),
                ),
            ],
            goto(5),
        ),
        BasicBlockData::new(
            vec![
                assign(
                    2,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(2))),
                        const_i32(11),
                    ),
                ),
                assign(
                    5,
                    Rvalue::BinaryOp(
                        BinOp::Add,
                        Operand::Copy(Place::from_local(LocalId(5))),
                        const_i32(1),
                    ),
                ),
            ],
            goto(5),
        ),
        // bb12: j += 1 -> bb3
        BasicBlockData::new(
            vec![assign(
                4,
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(4))),
                    const_i32(1),
                ),
            )],
            goto(3),
        ),
        // bb13: i += 1 -> bb1
        BasicBlockData::new(
            vec![assign(
                3,
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(3))),
                    const_i32(1),
                ),
            )],
            goto(1),
        ),
        // bb14: ret = acc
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

#[path = "wasm_stress_tests/call_chain.rs"]
mod call_chain;
