use super::*;

pub(crate) fn emit_simple_binop(
    body_name: &str,
    op: BinOp,
    lhs_ty: TyKind,
    val_ty: ValType,
    instrs: &mut Vec<WasmInstr>,
) -> Result<(), WasmEmitError> {
    let signed = matches!(lhs_ty, TyKind::Int(i) if i.signed());
    let instr = match (val_ty, op) {
        (ValType::I32, BinOp::BitXor) => WasmInstr::I32Xor,
        (ValType::I32, BinOp::BitAnd) => WasmInstr::I32And,
        (ValType::I32, BinOp::BitOr) => WasmInstr::I32Or,
        (ValType::I32, BinOp::Shl) => WasmInstr::I32Shl,
        (ValType::I32, BinOp::Shr) if signed => WasmInstr::I32ShrS,
        (ValType::I32, BinOp::Shr) => WasmInstr::I32ShrU,
        (ValType::I32, BinOp::Eq) => WasmInstr::I32Eq,
        (ValType::I32, BinOp::Ne) => WasmInstr::I32Ne,
        (ValType::I32, BinOp::Lt) if signed => WasmInstr::I32LtS,
        (ValType::I32, BinOp::Lt) => WasmInstr::I32LtU,
        (ValType::I32, BinOp::Le) if signed => WasmInstr::I32LeS,
        (ValType::I32, BinOp::Le) => WasmInstr::I32LeU,
        (ValType::I32, BinOp::Gt) if signed => WasmInstr::I32GtS,
        (ValType::I32, BinOp::Gt) => WasmInstr::I32GtU,
        (ValType::I32, BinOp::Ge) if signed => WasmInstr::I32GeS,
        (ValType::I32, BinOp::Ge) => WasmInstr::I32GeU,

        (ValType::I64, BinOp::BitXor) => WasmInstr::I64Xor,
        (ValType::I64, BinOp::BitAnd) => WasmInstr::I64And,
        (ValType::I64, BinOp::BitOr) => WasmInstr::I64Or,
        (ValType::I64, BinOp::Shl) => WasmInstr::I64Shl,
        (ValType::I64, BinOp::Shr) if signed => WasmInstr::I64ShrS,
        (ValType::I64, BinOp::Shr) => WasmInstr::I64ShrU,
        (ValType::I64, BinOp::Eq) => WasmInstr::I64Eq,
        (ValType::I64, BinOp::Ne) => WasmInstr::I64Ne,
        (ValType::I64, BinOp::Lt) if signed => WasmInstr::I64LtS,
        (ValType::I64, BinOp::Lt) => WasmInstr::I64LtU,
        (ValType::I64, BinOp::Le) if signed => WasmInstr::I64LeS,
        (ValType::I64, BinOp::Le) => WasmInstr::I64LeU,
        (ValType::I64, BinOp::Gt) if signed => WasmInstr::I64GtS,
        (ValType::I64, BinOp::Gt) => WasmInstr::I64GtU,
        (ValType::I64, BinOp::Ge) if signed => WasmInstr::I64GeS,
        (ValType::I64, BinOp::Ge) => WasmInstr::I64GeU,

        (ValType::F32, BinOp::Add) => WasmInstr::F32Add,
        (ValType::F32, BinOp::Sub) => WasmInstr::F32Sub,
        (ValType::F32, BinOp::Mul) => WasmInstr::F32Mul,
        (ValType::F32, BinOp::Div) => WasmInstr::F32Div,
        (ValType::F32, BinOp::Eq) => WasmInstr::F32Eq,
        (ValType::F32, BinOp::Ne) => WasmInstr::F32Ne,
        (ValType::F32, BinOp::Lt) => WasmInstr::F32Lt,
        (ValType::F32, BinOp::Le) => WasmInstr::F32Le,
        (ValType::F32, BinOp::Gt) => WasmInstr::F32Gt,
        (ValType::F32, BinOp::Ge) => WasmInstr::F32Ge,

        (ValType::F64, BinOp::Add) => WasmInstr::F64Add,
        (ValType::F64, BinOp::Sub) => WasmInstr::F64Sub,
        (ValType::F64, BinOp::Mul) => WasmInstr::F64Mul,
        (ValType::F64, BinOp::Div) => WasmInstr::F64Div,
        (ValType::F64, BinOp::Eq) => WasmInstr::F64Eq,
        (ValType::F64, BinOp::Ne) => WasmInstr::F64Ne,
        (ValType::F64, BinOp::Lt) => WasmInstr::F64Lt,
        (ValType::F64, BinOp::Le) => WasmInstr::F64Le,
        (ValType::F64, BinOp::Gt) => WasmInstr::F64Gt,
        (ValType::F64, BinOp::Ge) => WasmInstr::F64Ge,

        _ => {
            return Err(WasmEmitError::UnsupportedFeature {
                body_name: body_name.to_owned(),
                detail: format!("unsupported binary op {op:?} on {val_ty:?}"),
            });
        }
    };
    instrs.push(instr);
    if op == BinOp::Shl
        && let TyKind::Int(int_ty) = lhs_ty
    {
        emit_int_normalize(int_ty, instrs);
    }
    Ok(())
}

pub(crate) fn emit_cast_op(
    body_name: &str,
    kind: CastKind,
    src_ty: TyKind,
    target_ty: TyKind,
    src_val: ValType,
    dst_val: ValType,
    instrs: &mut Vec<WasmInstr>,
) -> Result<(), WasmEmitError> {
    let src_signed = matches!(src_ty, TyKind::Int(i) if i.signed());
    let dst_signed = matches!(target_ty, TyKind::Int(i) if i.signed());
    match (kind, src_val, dst_val) {
        (CastKind::IntToInt, ValType::I32, ValType::I64) => {
            instrs.push(if src_signed {
                WasmInstr::I64ExtendI32S
            } else {
                WasmInstr::I64ExtendI32U
            });
        }
        (CastKind::IntToInt, ValType::I64, ValType::I32) => {
            instrs.push(WasmInstr::I32WrapI64);
            if let TyKind::Int(dst_int) = target_ty {
                emit_int_normalize(dst_int, instrs);
            }
        }
        (CastKind::IntToInt, a, b) if a == b => {
            if src_ty != target_ty
                && let TyKind::Int(dst_int) = target_ty
            {
                emit_int_normalize(dst_int, instrs);
            }
        }
        (CastKind::IntToFloat, ValType::I32, ValType::F32) => instrs.push(if src_signed { WasmInstr::F32ConvertI32S } else { WasmInstr::F32ConvertI32U }),
        (CastKind::IntToFloat, ValType::I32, ValType::F64) => instrs.push(if src_signed { WasmInstr::F64ConvertI32S } else { WasmInstr::F64ConvertI32U }),
        (CastKind::IntToFloat, ValType::I64, ValType::F32) => instrs.push(if src_signed { WasmInstr::F32ConvertI64S } else { WasmInstr::F32ConvertI64U }),
        (CastKind::IntToFloat, ValType::I64, ValType::F64) => instrs.push(if src_signed { WasmInstr::F64ConvertI64S } else { WasmInstr::F64ConvertI64U }),
        (CastKind::FloatToInt, ValType::F32, ValType::I32) => {
            instrs.push(if dst_signed { WasmInstr::I32TruncF32S } else { WasmInstr::I32TruncF32U });
            if let TyKind::Int(dst_int) = target_ty {
                emit_int_normalize(dst_int, instrs);
            }
        }
        (CastKind::FloatToInt, ValType::F64, ValType::I32) => {
            instrs.push(if dst_signed { WasmInstr::I32TruncF64S } else { WasmInstr::I32TruncF64U });
            if let TyKind::Int(dst_int) = target_ty {
                emit_int_normalize(dst_int, instrs);
            }
        }
        (CastKind::FloatToInt, ValType::F32, ValType::I64) => instrs.push(if dst_signed { WasmInstr::I64TruncF32S } else { WasmInstr::I64TruncF32U }),
        (CastKind::FloatToInt, ValType::F64, ValType::I64) => instrs.push(if dst_signed { WasmInstr::I64TruncF64S } else { WasmInstr::I64TruncF64U }),
        (CastKind::FloatToFloat, ValType::F64, ValType::F32) => instrs.push(WasmInstr::F32DemoteF64),
        (CastKind::FloatToFloat, ValType::F32, ValType::F64) => instrs.push(WasmInstr::F64PromoteF32),
        (CastKind::FloatToFloat, a, b) if a == b => {}
        (CastKind::Misc, ValType::I32, ValType::I32) if target_ty == TyKind::Bool => {
            instrs.push(WasmInstr::I32Const(0));
            instrs.push(WasmInstr::I32Ne);
        }
        (CastKind::Misc, ValType::I32, ValType::I32) => {
            if let TyKind::Int(dst_int) = target_ty {
                emit_int_normalize(dst_int, instrs);
            }
        }
        (CastKind::Misc, ValType::I32, ValType::I64) => instrs.push(WasmInstr::I64ExtendI32U),
        _ => {
            return Err(WasmEmitError::UnsupportedFeature {
                body_name: body_name.to_owned(),
                detail: format!("unsupported cast {kind:?} from {src_ty:?} to {target_ty:?}"),
            });
        }
    }
    Ok(())
}

pub(crate) fn emit_unop_op(
    body_name: &str,
    op: UnOp,
    op_ty: TyKind,
    val_ty: ValType,
    val_tmp: Option<u32>,
    instrs: &mut Vec<WasmInstr>,
) -> Result<(), WasmEmitError> {
    match (op, op_ty, val_ty) {
        (UnOp::Neg, TyKind::Int(int_ty), _) => {
            let tmp = val_tmp.expect("int neg requires scratch local");
            instrs.push(WasmInstr::LocalSet(tmp));
            emit_checked_int_neg(int_ty, tmp, instrs);
        }
        (UnOp::Neg, _, ValType::F32) => instrs.push(WasmInstr::F32Neg),
        (UnOp::Neg, _, ValType::F64) => instrs.push(WasmInstr::F64Neg),
        (UnOp::Not, TyKind::Bool, ValType::I32) => instrs.push(WasmInstr::I32Eqz),
        (UnOp::Not, _, ValType::I32) => {
            instrs.push(WasmInstr::I32Const(-1));
            instrs.push(WasmInstr::I32Xor);
            if let TyKind::Int(int_ty) = op_ty
                && !int_ty.signed()
                && int_bits(int_ty) < 32
            {
                emit_int_normalize(int_ty, instrs);
            }
        }
        (UnOp::Not, _, ValType::I64) => {
            instrs.push(WasmInstr::I64Const(-1));
            instrs.push(WasmInstr::I64Xor);
        }
        _ => {
            return Err(WasmEmitError::UnsupportedFeature {
                body_name: body_name.to_owned(),
                detail: format!("unsupported unary op {op:?} on {op_ty:?}"),
            });
        }
    }
    Ok(())
}
