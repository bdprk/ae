use super::*;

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

#[test]
fn signed_i64_guards_combine_comparisons_as_i32() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    for (op, result) in [(BinOp::Mul, 42), (BinOp::Div, 1), (BinOp::Rem, 1)] {
        let body = binop_body("checked", IntTy::I64, op);
        let wat = emit_body_wat(&body).unwrap();
        assert!(wat.contains("i32.and") && !wat.contains("i64.and"), "{wat}");
        let bytes = emit_body_wasm(&body).unwrap();
        let mut child = match Command::new("node")
            .arg("-e")
            .arg(r#"
                const bytes = require("fs").readFileSync(0);
                const mod = new WebAssembly.Module(bytes);
                const {checked} = new WebAssembly.Instance(mod).exports;
                if (checked(7n, 6n) !== BigInt(process.argv[1])) throw Error("wrong value");
                try { checked(-(1n << 63n), -1n); }
                catch (e) { if (e instanceof WebAssembly.RuntimeError) process.exit(0); throw e; }
                throw Error("missing overflow trap");
            "#)
            .arg(result.to_string())
            .stdin(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => panic!("{e}"),
        };
        child.stdin.take().unwrap().write_all(&bytes).unwrap();
        assert!(child.wait().unwrap().success(), "{op:?}");
    }
}
