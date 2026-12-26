use ae_codegen_wasm::{
    WASM_TARGET, WasmEmitError, emit_body_wasm, emit_body_wat, emit_module_wasm,
    emit_module_wat, validate_wasm_binary,
};
use ae_layout::{Layout, struct_layout};
use ae_mir::{
    AggregateKind, BasicBlockData, BinOp, Body, CastKind, ConstFloat, ConstValue, Constant,
    LocalDecl, LocalId, LocalKind, Mutability, Operand, Place, ProjectionElem, Rvalue, Statement,
    StatementKind, Terminator, TerminatorKind, UnOp,
};
use ae_ty::{FloatTy, IntTy, TyKind};

fn local(ty: TyKind, kind: LocalKind) -> LocalDecl {
    LocalDecl::new(ty, Mutability::Mut, kind)
}

fn const_i32(v: i32) -> Operand {
    Operand::Constant(Constant::new(TyKind::Int(IntTy::I32), ConstValue::Int(i128::from(v))))
}

fn const_u8(v: u8) -> Operand {
    Operand::Constant(Constant::new(TyKind::Int(IntTy::U8), ConstValue::Int(i128::from(v))))
}

fn const_i64(v: i64) -> Operand {
    Operand::Constant(Constant::new(TyKind::Int(IntTy::I64), ConstValue::Int(i128::from(v))))
}

fn const_f32(v: f32) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Float(FloatTy::F32),
        ConstValue::Float(ConstFloat::from_f64(f64::from(v))),
    ))
}

fn const_f64(v: f64) -> Operand {
    Operand::Constant(Constant::new(
        TyKind::Float(FloatTy::F64),
        ConstValue::Float(ConstFloat::from_f64(v)),
    ))
}

fn proj(local_idx: u32, elems: Vec<ProjectionElem>) -> Place {
    Place::from_local(LocalId(local_idx)).with_projection(elems)
}

#[test]
fn fixed_array_repeat_init_and_indexed_read_validates() {
    // Models `[val; 4]` as `AggregateKind::Array(i32, 0)` with 4 repeated operands
    // (since `ae_mir::Rvalue` does not have a dedicated `Repeat` variant).
    let mut body = Body::new("repeat_array_read", 2);
    let arr_ty = TyKind::ArrayOf(0, 4);
    body.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
        local(arr_ty, LocalKind::Temp),
    ];
    let val = Operand::Copy(Place::from_local(LocalId(1)));
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(3)),
                Rvalue::Aggregate(
                    AggregateKind::Array(TyKind::Int(IntTy::I32), 0),
                    vec![val; 4],
                ),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::Use(Operand::Copy(proj(3, vec![ProjectionElem::Index(LocalId(2))]))),
            )),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let wasm = emit_body_wasm(&body).expect("emit repeat array wasm");
    let summary = validate_wasm_binary(&wasm).expect("valid wasm binary");
    assert_eq!(summary.func_count, 1);
    assert!(summary.has_memory);

    let wat1 = emit_body_wat(&body).expect("emit repeat array wat");
    let wat2 = emit_body_wat(&body).expect("emit repeat array wat deterministic");
    assert_eq!(wat1, wat2);
    assert!(wat1.contains("i32.store"));
    assert!(wat1.contains("i32.load"));
}

#[test]
fn tuple_construction_field_projection_and_nested_tuple_struct() {
    // Tuple0 = (u8, i64) -> Struct(0)
    // Tuple1 = (Tuple0, f32) -> Struct(1)
    // UnitTuple = () -> Unit
    let mut body = Body::new("tuple_nested_ops", 0);
    body.meta_mut().struct_layouts.insert(
        0,
        vec![TyKind::Int(IntTy::U8), TyKind::Int(IntTy::I64)],
    );
    body.meta_mut().struct_layouts.insert(
        1,
        vec![TyKind::Struct(0), TyKind::Float(FloatTy::F32)],
    );
    body.locals = vec![
        local(TyKind::Int(IntTy::I64), LocalKind::ReturnPlace),
        local(TyKind::Struct(0), LocalKind::Temp),
        local(TyKind::Struct(1), LocalKind::Temp),
        local(TyKind::Unit, LocalKind::Temp),
        local(TyKind::Int(IntTy::I64), LocalKind::Temp),
        local(TyKind::Float(FloatTy::F32), LocalKind::Temp),
        local(TyKind::Int(IntTy::I64), LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            // _3 = ()
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(3)),
                Rvalue::Aggregate(AggregateKind::Tuple, vec![]),
            )),
            // _1 = (7_u8, 100_i64)
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(1)),
                Rvalue::Aggregate(
                    AggregateKind::Tuple,
                    vec![const_u8(7), const_i64(100)],
                ),
            )),
            // _2 = (_1, 2.5_f32)
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(2)),
                Rvalue::Aggregate(
                    AggregateKind::Tuple,
                    vec![
                        Operand::Copy(Place::from_local(LocalId(1))),
                        const_f32(2.5),
                    ],
                ),
            )),
            // _2.0.1 = 250_i64
            Statement::new(StatementKind::Assign(
                proj(2, vec![ProjectionElem::Field(0), ProjectionElem::Field(1)]),
                Rvalue::Use(const_i64(250)),
            )),
            // _4 = _2.0.1
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(4)),
                Rvalue::Use(Operand::Copy(proj(
                    2,
                    vec![ProjectionElem::Field(0), ProjectionElem::Field(1)],
                ))),
            )),
            // _5 = _2.1
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(5)),
                Rvalue::Use(Operand::Copy(proj(2, vec![ProjectionElem::Field(1)]))),
            )),
            // _6 = _5 as i64
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(6)),
                Rvalue::Cast(
                    CastKind::FloatToInt,
                    Operand::Copy(Place::from_local(LocalId(5))),
                    TyKind::Int(IntTy::I64),
                ),
            )),
            // _0 = _4 + _6
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(4))),
                    Operand::Copy(Place::from_local(LocalId(6))),
                ),
            )),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    assert_eq!(WASM_TARGET, ae_layout::TargetSpec::Wasm32Unknown);
    let inner_layout = struct_layout(
        &[
            Layout { size: 1, align: 1 },
            Layout { size: 8, align: 8 },
        ],
        true,
    )
    .unwrap();
    assert_eq!(inner_layout.field_offsets, vec![0, 8]);

    let wasm = emit_body_wasm(&body).expect("emit tuple wasm");
    let summary = validate_wasm_binary(&wasm).expect("valid tuple wasm");
    assert_eq!(summary.func_count, 1);
    assert!(summary.has_memory);

    let wat1 = emit_body_wat(&body).expect("emit tuple wat");
    let wat2 = emit_body_wat(&body).expect("emit tuple wat deterministic");
    assert_eq!(wat1, wat2);
    assert!(wat1.contains("i64.store offset="));
    assert!(wat1.contains("f32.store offset="));
    assert!(wat1.contains("i64.load offset="));
    assert!(wat1.contains("f32.load offset="));
}

#[test]
fn non_empty_tuple_on_unit_place_returns_error() {
    let mut body = Body::new("bad_unit_tuple", 0);
    body.locals = vec![
        local(TyKind::Unit, LocalKind::ReturnPlace),
        local(TyKind::Unit, LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(1)),
            Rvalue::Aggregate(AggregateKind::Tuple, vec![const_i32(1)]),
        ))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let err = emit_body_wasm(&body).expect_err("non-empty tuple into Unit should fail");
    assert!(matches!(err, WasmEmitError::UnsupportedFeature { .. }));
}

#[test]
fn float_negation_comparisons_and_int_float_casts_binary_and_wat() {
    let mut neg_cmp_body = Body::new("float_neg_and_cmp", 4);
    neg_cmp_body.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::Float(FloatTy::F32), LocalKind::Arg),
        local(TyKind::Float(FloatTy::F32), LocalKind::Arg),
        local(TyKind::Float(FloatTy::F64), LocalKind::Arg),
        local(TyKind::Float(FloatTy::F64), LocalKind::Arg),
        local(TyKind::Float(FloatTy::F32), LocalKind::Temp),
        local(TyKind::Float(FloatTy::F64), LocalKind::Temp),
        local(TyKind::Bool, LocalKind::Temp),
    ];
    let mut stmts = vec![
        Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(5)),
            Rvalue::UnaryOp(UnOp::Neg, Operand::Copy(Place::from_local(LocalId(1)))),
        )),
        Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(6)),
            Rvalue::UnaryOp(UnOp::Neg, Operand::Copy(Place::from_local(LocalId(3)))),
        )),
    ];
    for op in [BinOp::Eq, BinOp::Ne, BinOp::Lt, BinOp::Le, BinOp::Gt, BinOp::Ge] {
        stmts.push(Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(7)),
            Rvalue::BinaryOp(
                op,
                Operand::Copy(Place::from_local(LocalId(5))),
                Operand::Copy(Place::from_local(LocalId(2))),
            ),
        )));
        stmts.push(Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(7)),
            Rvalue::BinaryOp(
                op,
                Operand::Copy(Place::from_local(LocalId(6))),
                Operand::Copy(Place::from_local(LocalId(4))),
            ),
        )));
    }
    stmts.push(Statement::new(StatementKind::Assign(
        Place::from_local(LocalId(0)),
        Rvalue::Cast(
            CastKind::Misc,
            Operand::Copy(Place::from_local(LocalId(7))),
            TyKind::Int(IntTy::I32),
        ),
    )));
    neg_cmp_body.basic_blocks = vec![BasicBlockData::new(
        stmts,
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let mut cast_body = Body::new("int_float_roundtrip_casts", 4);
    cast_body.locals = vec![
        local(TyKind::Float(FloatTy::F64), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
        local(TyKind::Int(IntTy::U32), LocalKind::Arg),
        local(TyKind::Int(IntTy::I64), LocalKind::Arg),
        local(TyKind::Int(IntTy::U64), LocalKind::Arg),
        local(TyKind::Float(FloatTy::F32), LocalKind::Temp),
        local(TyKind::Float(FloatTy::F64), LocalKind::Temp),
        local(TyKind::Int(IntTy::I32), LocalKind::Temp),
        local(TyKind::Int(IntTy::U32), LocalKind::Temp),
        local(TyKind::Int(IntTy::I64), LocalKind::Temp),
        local(TyKind::Int(IntTy::U64), LocalKind::Temp),
    ];
    let mut cast_stmts = Vec::new();
    for (arg_idx, int_ty) in [
        (1, IntTy::I32),
        (2, IntTy::U32),
        (3, IntTy::I64),
        (4, IntTy::U64),
    ] {
        let tmp_slot = 6 + arg_idx;
        for (float_slot, float_ty) in [(5, FloatTy::F32), (6, FloatTy::F64)] {
            cast_stmts.push(Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(float_slot)),
                Rvalue::Cast(
                    CastKind::IntToFloat,
                    Operand::Copy(Place::from_local(LocalId(arg_idx))),
                    TyKind::Float(float_ty),
                ),
            )));
            cast_stmts.push(Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(tmp_slot)),
                Rvalue::Cast(
                    CastKind::FloatToInt,
                    Operand::Copy(Place::from_local(LocalId(float_slot))),
                    TyKind::Int(int_ty),
                ),
            )));
        }
    }
    cast_stmts.push(Statement::new(StatementKind::Assign(
        Place::from_local(LocalId(0)),
        Rvalue::Use(const_f64(1.0)),
    )));
    cast_body.basic_blocks = vec![BasicBlockData::new(
        cast_stmts,
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let bodies = [neg_cmp_body, cast_body];
    let wasm = emit_module_wasm(&bodies).expect("emit float ops module wasm");
    let summary = validate_wasm_binary(&wasm).expect("valid float ops module wasm");
    assert_eq!(summary.func_count, 2);

    let wat1 = emit_module_wat(&bodies).expect("emit float ops module wat");
    let wat2 = emit_module_wat(&bodies).expect("emit float ops module wat deterministic");
    assert_eq!(wat1, wat2);

    for expected in [
        "f32.neg",
        "f64.neg",
        "f32.eq",
        "f32.ne",
        "f32.lt",
        "f32.le",
        "f32.gt",
        "f32.ge",
        "f64.eq",
        "f64.ne",
        "f64.lt",
        "f64.le",
        "f64.gt",
        "f64.ge",
        "f32.convert_i32_s",
        "f32.convert_i32_u",
        "f32.convert_i64_s",
        "f32.convert_i64_u",
        "f64.convert_i32_s",
        "f64.convert_i32_u",
        "f64.convert_i64_s",
        "f64.convert_i64_u",
        "i32.trunc_f32_s",
        "i32.trunc_f32_u",
        "i32.trunc_f64_s",
        "i32.trunc_f64_u",
        "i64.trunc_f32_s",
        "i64.trunc_f32_u",
        "i64.trunc_f64_s",
        "i64.trunc_f64_u",
    ] {
        assert!(wat1.contains(expected), "WAT missing `{expected}`");
    }
}
