use ae_codegen_wasm::encode::WASM_MAGIC_AND_VERSION;
use ae_codegen_wasm::{
    WasmEmitError, decode_sleb128, decode_uleb128, emit_body_wasm, emit_body_wat,
    emit_module_wasm, emit_module_wat, encode_sleb128, encode_uleb128,
};
use ae_mir::{
    AssertMessage, BasicBlockData, BasicBlockId, BinOp, Body, CastKind, ConstFloat, ConstValue,
    Constant, LocalDecl, LocalId, LocalKind, Mutability, Operand, Place, Rvalue,
    Statement, StatementKind, SwitchTargets, Terminator, TerminatorKind, UnOp,
};
use ae_ty::{DefId, FloatTy, IntTy, TyKind};

fn local(ty: TyKind, kind: LocalKind) -> LocalDecl {
    LocalDecl::new(ty, Mutability::Mut, kind)
}

fn const_i32(v: i32) -> Operand {
    Operand::Constant(Constant::new(TyKind::Int(IntTy::I32), ConstValue::Int(i128::from(v))))
}

fn const_u32(v: u32) -> Operand {
    Operand::Constant(Constant::new(TyKind::Int(IntTy::U32), ConstValue::Int(i128::from(v))))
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

fn const_bool(b: bool) -> Operand {
    Operand::Constant(Constant::new(TyKind::Bool, ConstValue::Bool(b)))
}

fn parse_section_ids(wasm: &[u8]) -> Vec<u8> {
    assert!(wasm.len() >= 8);
    assert_eq!(&wasm[0..8], &WASM_MAGIC_AND_VERSION);
    let mut ids = Vec::new();
    let mut pos = 8;
    while pos < wasm.len() {
        let id = wasm[pos];
        pos += 1;
        let (len, consumed) = decode_uleb128(&wasm[pos..]).expect("valid section length");
        pos += consumed + (len as usize);
        ids.push(id);
    }
    assert_eq!(pos, wasm.len(), "section lengths must sum to module size");
    ids
}

#[test]
fn leb128_round_trips() {
    for &v in &[0u64, 1, 127, 128, 16_384, u32::MAX as u64, u64::MAX] {
        let mut buf = Vec::new();
        encode_uleb128(v, &mut buf);
        let (decoded, len) = decode_uleb128(&buf).expect("decode uleb128");
        assert_eq!(decoded, v);
        assert_eq!(len, buf.len());
    }
    for &v in &[0i64, 1, -1, 63, -64, 64, -65, i32::MIN as i64, i32::MAX as i64, i64::MIN, i64::MAX] {
        let mut buf = Vec::new();
        encode_sleb128(v, &mut buf);
        let (decoded, len) = decode_sleb128(&buf).expect("decode sleb128");
        assert_eq!(decoded, v);
        assert_eq!(len, buf.len());
    }
}

#[test]
fn single_function_arithmetic_and_determinism() {
    let mut body = Body::new("add_mul", 2);
    body.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
        local(TyKind::Int(IntTy::I32), LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(3)),
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(1))),
                    Operand::Copy(Place::from_local(LocalId(2))),
                ),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::BinaryOp(
                    BinOp::Mul,
                    Operand::Copy(Place::from_local(LocalId(3))),
                    const_i32(2),
                ),
            )),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let wasm1 = emit_body_wasm(&body).expect("emit wasm");
    let wasm2 = emit_body_wasm(&body).expect("emit wasm again");
    assert_eq!(wasm1, wasm2, "WASM binary output must be deterministic");
    assert_eq!(parse_section_ids(&wasm1), vec![1, 3, 7, 10]);

    let wat1 = emit_body_wat(&body).expect("emit wat");
    let wat2 = emit_body_wat(&body).expect("emit wat again");
    assert_eq!(wat1, wat2, "WAT output must be deterministic");
    assert!(wat1.contains("(func $add_mul (;0;) (param $p0 i32) (param $p1 i32) (result i32)"));
    assert!(wat1.contains("i32.add"));
    assert!(wat1.contains("i32.mul"));
    assert!(wat1.contains("(export \"add_mul\" (func 0))"));
}

#[test]
fn multi_function_loop_branch_assert_and_call() {
    let helper_id = DefId(10);
    let mut helper = Body::new("double_u32", 1);
    helper.def = Some(helper_id);
    helper.locals = vec![
        local(TyKind::Int(IntTy::U32), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::U32), LocalKind::Arg),
    ];
    helper.basic_blocks = vec![BasicBlockData::new(
        vec![Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(0)),
            Rvalue::BinaryOp(
                BinOp::Shl,
                Operand::Copy(Place::from_local(LocalId(1))),
                const_u32(1),
            ),
        ))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    // sum_loop(n: i32) -> i32: asserts n >= 0, loops i from 0..n, calls double_u32
    let main_id = DefId(20);
    let mut sum_loop = Body::new("sum_loop", 1);
    sum_loop.def = Some(main_id);
    sum_loop.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace), // _0: acc
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),         // _1: n
        local(TyKind::Int(IntTy::I32), LocalKind::Var),         // _2: i
        local(TyKind::Bool, LocalKind::Temp),                   // _3: cond
        local(TyKind::Int(IntTy::U32), LocalKind::Temp),        // _4: arg_u32
        local(TyKind::Int(IntTy::U32), LocalKind::Temp),        // _5: call_res
    ];

    let fn_op = Operand::Constant(Constant::new(
        TyKind::Fn(0),
        ConstValue::FnDef(helper_id),
    ));

    // bb0: assert n >= 0 -> bb1
    let bb0 = BasicBlockData::new(
        vec![
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::Use(const_i32(0)),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(2)),
                Rvalue::Use(const_i32(0)),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(3)),
                Rvalue::BinaryOp(
                    BinOp::Ge,
                    Operand::Copy(Place::from_local(LocalId(1))),
                    const_i32(0),
                ),
            )),
        ],
        Some(Terminator::new(TerminatorKind::Assert {
            cond: Operand::Copy(Place::from_local(LocalId(3))),
            expected: true,
            msg: AssertMessage::Custom("n must be non-negative".into()),
            target: BasicBlockId(1),
        })),
    );

    // bb1: if i < n -> bb2 else bb4
    let bb1 = BasicBlockData::new(
        vec![Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(3)),
            Rvalue::BinaryOp(
                BinOp::Lt,
                Operand::Copy(Place::from_local(LocalId(2))),
                Operand::Copy(Place::from_local(LocalId(1))),
            ),
        ))],
        Some(Terminator::new(TerminatorKind::SwitchInt {
            discr: Operand::Copy(Place::from_local(LocalId(3))),
            targets: SwitchTargets::if_bool(BasicBlockId(2), BasicBlockId(4)),
        })),
    );

    // bb2: _4 = _2 as u32; _5 = double_u32(_4) -> bb3
    let bb2 = BasicBlockData::new(
        vec![Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(4)),
            Rvalue::Cast(
                CastKind::IntToInt,
                Operand::Copy(Place::from_local(LocalId(2))),
                TyKind::Int(IntTy::U32),
            ),
        ))],
        Some(Terminator::new(TerminatorKind::Call {
            func: fn_op,
            args: vec![Operand::Copy(Place::from_local(LocalId(4)))],
            destination: Place::from_local(LocalId(5)),
            target: Some(BasicBlockId(3)),
        })),
    );

    // bb3: acc += _5 as i32; i += 1; goto bb1
    let bb3 = BasicBlockData::new(
        vec![
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(0))),
                    Operand::Copy(Place::from_local(LocalId(5))),
                ),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(2)),
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(2))),
                    const_i32(1),
                ),
            )),
        ],
        Some(Terminator::new(TerminatorKind::Goto {
            target: BasicBlockId(1),
        })),
    );

    // bb4: return
    let bb4 = BasicBlockData::new(Vec::new(), Some(Terminator::new(TerminatorKind::Return)));

    sum_loop.basic_blocks = vec![bb0, bb1, bb2, bb3, bb4];

    let bodies = [helper, sum_loop];
    let wasm = emit_module_wasm(&bodies).expect("emit multi-function wasm");
    assert_eq!(parse_section_ids(&wasm), vec![1, 3, 7, 10]);

    let wat = emit_module_wat(&bodies).expect("emit multi-function wat");
    assert!(wat.contains("call 0"));
    assert!(wat.contains("br_table"));
    assert!(wat.contains("unreachable"));
    assert!(wat.contains("(export \"double_u32\" (func 0))"));
    assert!(wat.contains("(export \"sum_loop\" (func 1))"));
}

#[test]
fn float_i64_unit_and_casts() {
    let mut body = Body::new("numeric_casts", 3);
    body.locals = vec![
        local(TyKind::Float(FloatTy::F64), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I64), LocalKind::Arg),
        local(TyKind::Float(FloatTy::F32), LocalKind::Arg),
        local(TyKind::Unit, LocalKind::Arg),
        local(TyKind::Float(FloatTy::F64), LocalKind::Temp),
        local(TyKind::Float(FloatTy::F64), LocalKind::Temp),
        local(TyKind::Bool, LocalKind::Temp),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(4)),
                Rvalue::Cast(
                    CastKind::IntToFloat,
                    Operand::Copy(Place::from_local(LocalId(1))),
                    TyKind::Float(FloatTy::F64),
                ),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(5)),
                Rvalue::Cast(
                    CastKind::FloatToFloat,
                    Operand::Copy(Place::from_local(LocalId(2))),
                    TyKind::Float(FloatTy::F64),
                ),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(6)),
                Rvalue::UnaryOp(UnOp::Not, const_bool(false)),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::BinaryOp(
                    BinOp::Add,
                    Operand::Copy(Place::from_local(LocalId(4))),
                    Operand::Copy(Place::from_local(LocalId(5))),
                ),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(4)),
                Rvalue::UnaryOp(UnOp::Neg, const_f64(1.5)),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(2)),
                Rvalue::Use(const_f32(2.5)),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(1)),
                Rvalue::Use(const_i64(42)),
            )),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let wasm = emit_body_wasm(&body).expect("emit numeric_casts");
    assert_eq!(parse_section_ids(&wasm), vec![1, 3, 7, 10]);
    let wat = emit_body_wat(&body).expect("emit numeric_casts wat");
    assert!(wat.contains("(func $numeric_casts (;0;) (param $p0 i64) (param $p1 f32) (result f64)"));
    assert!(wat.contains("f64.convert_i64_s"));
    assert!(wat.contains("f64.promote_f32"));
    assert!(wat.contains("f64.add"));
}

#[test]
fn unsupported_constructs_return_structured_errors() {
    // 1. Empty module
    assert_eq!(emit_module_wasm(&[]), Err(WasmEmitError::EmptyModule));

    // 2. Unsupported type (String)
    let mut str_body = Body::new("bad_type", 0);
    str_body.locals = vec![local(TyKind::String, LocalKind::ReturnPlace)];
    str_body.basic_blocks = vec![BasicBlockData::new(
        Vec::new(),
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    assert!(matches!(
        emit_body_wasm(&str_body),
        Err(WasmEmitError::UnsupportedType { .. })
    ));

    // 3. Unsupported feature (float remainder)
    let mut rem_body = Body::new("bad_rem", 2);
    rem_body.locals = vec![
        local(TyKind::Float(FloatTy::F32), LocalKind::ReturnPlace),
        local(TyKind::Float(FloatTy::F32), LocalKind::Arg),
        local(TyKind::Float(FloatTy::F32), LocalKind::Arg),
    ];
    rem_body.basic_blocks = vec![BasicBlockData::new(
        vec![Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(0)),
            Rvalue::BinaryOp(
                BinOp::Rem,
                Operand::Copy(Place::from_local(LocalId(1))),
                Operand::Copy(Place::from_local(LocalId(2))),
            ),
        ))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    assert!(matches!(
        emit_body_wasm(&rem_body),
        Err(WasmEmitError::UnsupportedFeature { .. })
    ));

    // 4. Unresolved call
    let mut call_body = Body::new("bad_call", 0);
    call_body.locals = vec![local(TyKind::Unit, LocalKind::ReturnPlace)];
    call_body.basic_blocks = vec![
        BasicBlockData::new(
            Vec::new(),
            Some(Terminator::new(TerminatorKind::Call {
                func: Operand::Constant(Constant::new(
                    TyKind::Fn(0),
                    ConstValue::FnDef(DefId(999)),
                )),
                args: Vec::new(),
                destination: Place::from_local(LocalId(0)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(Vec::new(), Some(Terminator::new(TerminatorKind::Return))),
    ];
    assert_eq!(
        emit_body_wasm(&call_body),
        Err(WasmEmitError::UnresolvedCall {
            body_name: "bad_call".into(),
            def_id: DefId(999),
        })
    );

    // 5. A call to a registered intrinsic names the intrinsic instead of
    // reporting an anonymous unresolved DefId.
    let mut intrinsic_body = Body::new("bad_intrinsic", 0);
    intrinsic_body.locals = vec![local(TyKind::Unit, LocalKind::ReturnPlace)];
    intrinsic_body.meta_mut().intrinsics.insert(DefId(777), "print".into());
    intrinsic_body.basic_blocks = vec![
        BasicBlockData::new(
            Vec::new(),
            Some(Terminator::new(TerminatorKind::Call {
                func: Operand::Constant(Constant::new(
                    TyKind::Fn(0),
                    ConstValue::FnDef(DefId(777)),
                )),
                args: Vec::new(),
                destination: Place::from_local(LocalId(0)),
                target: Some(BasicBlockId(1)),
            })),
        ),
        BasicBlockData::new(Vec::new(), Some(Terminator::new(TerminatorKind::Return))),
    ];
    assert!(
        matches!(
            emit_body_wasm(&intrinsic_body),
            Err(WasmEmitError::UnsupportedFeature { detail, .. }) if detail.contains("print")
        ),
        "expected an unsupported-intrinsic diagnostic naming `print`"
    );

    // 5. Invalid MIR (no basic blocks)
    let mut invalid = Body::new("empty_cfg", 0);
    invalid.locals = vec![local(TyKind::Unit, LocalKind::ReturnPlace)];
    assert!(matches!(
        emit_body_wasm(&invalid),
        Err(WasmEmitError::InvalidMir { .. })
    ));
}

fn binop_body(name: &str, int_ty: IntTy, op: BinOp) -> Body {
    let ty = TyKind::Int(int_ty);
    let mut body = Body::new(name, 2);
    body.locals = vec![
        local(ty, LocalKind::ReturnPlace),
        local(ty, LocalKind::Arg),
        local(ty, LocalKind::Arg),
    ];
    body.basic_blocks = vec![BasicBlockData::new(
        vec![Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(0)),
            Rvalue::BinaryOp(
                op,
                Operand::Copy(Place::from_local(LocalId(1))),
                Operand::Copy(Place::from_local(LocalId(2))),
            ),
        ))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    body
}

fn code_section_bytes(wasm: &[u8]) -> &[u8] {
    let mut pos = 8;
    while pos < wasm.len() {
        let id = wasm[pos];
        pos += 1;
        let (len, consumed) = decode_uleb128(&wasm[pos..]).expect("valid section length");
        pos += consumed;
        let end = pos + (len as usize);
        if id == 10 {
            return &wasm[pos..end];
        }
        pos = end;
    }
    panic!("missing code section");
}

#[test]
fn checked_arithmetic_emits_overflow_traps_in_wasm_and_wat() {
    for (int_ty, op, expected_instr) in [
        (IntTy::I32, BinOp::Add, "i32.add"),
        (IntTy::I32, BinOp::Sub, "i32.sub"),
        (IntTy::I32, BinOp::Mul, "i32.mul"),
        (IntTy::I64, BinOp::Add, "i64.add"),
        (IntTy::I64, BinOp::Sub, "i64.sub"),
        (IntTy::I64, BinOp::Mul, "i64.mul"),
        (IntTy::I8, BinOp::Add, "i32.add"),
        (IntTy::U8, BinOp::Sub, "i32.sub"),
        (IntTy::I16, BinOp::Mul, "i32.mul"),
        (IntTy::U64, BinOp::Mul, "i64.mul"),
    ] {
        let body = binop_body("checked_op", int_ty, op);
        let wasm = emit_body_wasm(&body).expect("emit wasm");
        assert_eq!(parse_section_ids(&wasm), vec![1, 3, 7, 10]);
        // Code section must contain at least one `unreachable` (0x00) trap.
        assert!(
            code_section_bytes(&wasm).contains(&0x00),
            "expected unreachable opcode in binary for {int_ty:?} {op:?}"
        );
        let wat = emit_body_wat(&body).expect("emit wat");
        assert!(wat.contains(expected_instr), "missing {expected_instr} in WAT");
        assert!(wat.contains("unreachable"), "missing unreachable trap in WAT");
    }

    // Signed unary negation also emits an INT_MIN overflow trap.
    let mut neg_body = Body::new("neg_i32", 1);
    neg_body.locals = vec![
        local(TyKind::Int(IntTy::I32), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
    ];
    neg_body.basic_blocks = vec![BasicBlockData::new(
        vec![Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(0)),
            Rvalue::UnaryOp(UnOp::Neg, Operand::Copy(Place::from_local(LocalId(1)))),
        ))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    let neg_wat = emit_body_wat(&neg_body).expect("emit neg wat");
    assert!(neg_wat.contains("-2147483648"));
    assert!(neg_wat.contains("unreachable"));
}

#[test]
fn div_and_rem_emit_zero_and_int_min_traps() {
    for (int_ty, op, expected_instr, min_lit) in [
        (IntTy::I32, BinOp::Div, "i32.div_s", Some("-2147483648")),
        (IntTy::I32, BinOp::Rem, "i32.rem_s", Some("-2147483648")),
        (IntTy::U32, BinOp::Div, "i32.div_u", None),
        (IntTy::I64, BinOp::Div, "i64.div_s", Some("-9223372036854775808")),
        (IntTy::I64, BinOp::Rem, "i64.rem_s", Some("-9223372036854775808")),
        (IntTy::I8, BinOp::Div, "i32.div_s", Some("-128")),
    ] {
        let body = binop_body("div_rem", int_ty, op);
        let wasm = emit_body_wasm(&body).expect("emit div/rem wasm");
        assert_eq!(parse_section_ids(&wasm), vec![1, 3, 7, 10]);
        assert!(code_section_bytes(&wasm).contains(&0x00));

        let wat = emit_body_wat(&body).expect("emit div/rem wat");
        assert!(wat.contains(expected_instr));
        assert!(wat.contains(if matches!(int_ty, IntTy::I64) { "i64.eqz" } else { "i32.eqz" }));
        assert!(wat.contains("unreachable"));
        if let Some(lit) = min_lit {
            assert!(wat.contains(lit), "missing INT_MIN check {lit} in WAT:\n{wat}");
        }
    }
}

#[test]
fn full_int_width_mapping_and_narrow_casts() {
    // 1. All 10 IntTy variants map to Wasm32Unknown types (isize/usize -> i32).
    let mut sig_body = Body::new("all_int_widths", 10);
    sig_body.locals = vec![
        local(TyKind::Int(IntTy::Usize), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I8), LocalKind::Arg),
        local(TyKind::Int(IntTy::U8), LocalKind::Arg),
        local(TyKind::Int(IntTy::I16), LocalKind::Arg),
        local(TyKind::Int(IntTy::U16), LocalKind::Arg),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
        local(TyKind::Int(IntTy::U32), LocalKind::Arg),
        local(TyKind::Int(IntTy::Isize), LocalKind::Arg),
        local(TyKind::Int(IntTy::Usize), LocalKind::Arg),
        local(TyKind::Int(IntTy::I64), LocalKind::Arg),
        local(TyKind::Int(IntTy::U64), LocalKind::Arg),
    ];
    sig_body.basic_blocks = vec![BasicBlockData::new(
        vec![Statement::new(StatementKind::Assign(
            Place::from_local(LocalId(0)),
            Rvalue::Use(Operand::Copy(Place::from_local(LocalId(8)))),
        ))],
        Some(Terminator::new(TerminatorKind::Return)),
    )];
    let sig_wat = emit_body_wat(&sig_body).expect("emit all_int_widths wat");
    assert!(sig_wat.contains(
        "(func $all_int_widths (;0;) (param $p0 i32) (param $p1 i32) (param $p2 i32) (param $p3 i32) (param $p4 i32) (param $p5 i32) (param $p6 i32) (param $p7 i32) (param $p8 i64) (param $p9 i64) (result i32)"
    ));

    // 2. Narrow integer casts emit masking and sign-extension in both WASM and WAT.
    let mut cast_body = Body::new("narrow_casts", 2);
    cast_body.locals = vec![
        local(TyKind::Int(IntTy::I64), LocalKind::ReturnPlace),
        local(TyKind::Int(IntTy::I32), LocalKind::Arg),
        local(TyKind::Int(IntTy::I64), LocalKind::Arg),
        local(TyKind::Int(IntTy::U8), LocalKind::Temp),
        local(TyKind::Int(IntTy::I8), LocalKind::Temp),
        local(TyKind::Int(IntTy::U16), LocalKind::Temp),
        local(TyKind::Int(IntTy::I16), LocalKind::Temp),
    ];
    cast_body.basic_blocks = vec![BasicBlockData::new(
        vec![
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(3)),
                Rvalue::Cast(
                    CastKind::IntToInt,
                    Operand::Copy(Place::from_local(LocalId(1))),
                    TyKind::Int(IntTy::U8),
                ),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(4)),
                Rvalue::Cast(
                    CastKind::IntToInt,
                    Operand::Copy(Place::from_local(LocalId(3))),
                    TyKind::Int(IntTy::I8),
                ),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(5)),
                Rvalue::Cast(
                    CastKind::IntToInt,
                    Operand::Copy(Place::from_local(LocalId(2))),
                    TyKind::Int(IntTy::U16),
                ),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(6)),
                Rvalue::Cast(
                    CastKind::IntToInt,
                    Operand::Copy(Place::from_local(LocalId(2))),
                    TyKind::Int(IntTy::I16),
                ),
            )),
            Statement::new(StatementKind::Assign(
                Place::from_local(LocalId(0)),
                Rvalue::Cast(
                    CastKind::IntToInt,
                    Operand::Copy(Place::from_local(LocalId(4))),
                    TyKind::Int(IntTy::I64),
                ),
            )),
        ],
        Some(Terminator::new(TerminatorKind::Return)),
    )];

    let cast_wasm = emit_body_wasm(&cast_body).expect("emit narrow_casts wasm");
    assert_eq!(parse_section_ids(&cast_wasm), vec![1, 3, 7, 10]);
    let cast_wat = emit_body_wat(&cast_body).expect("emit narrow_casts wat");
    assert!(cast_wat.contains("i32.const 255"));
    assert!(cast_wat.contains("i32.const 65535"));
    assert!(cast_wat.contains("i32.const 24"));
    assert!(cast_wat.contains("i32.shr_s"));
    assert!(cast_wat.contains("i32.const 16"));
    assert!(cast_wat.contains("i32.wrap_i64"));
    assert!(cast_wat.contains("i64.extend_i32_s"));
}
