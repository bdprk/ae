//! Checked integer arithmetic and width-normalization helpers for WASM 1.0.

use ae_mir::{BinOp, CastKind, UnOp};
use ae_ty::{IntTy, TyKind};

use crate::WasmEmitError;
use crate::encode::{BlockType, ValType, WasmInstr};

/// Returns the bit width of `int_ty` under `TargetSpec::Wasm32Unknown`.
pub(crate) const fn int_bits(int_ty: IntTy) -> u32 {
    match int_ty {
        IntTy::I8 | IntTy::U8 => 8,
        IntTy::I16 | IntTy::U16 => 16,
        IntTy::I32 | IntTy::U32 | IntTy::Isize | IntTy::Usize => 32,
        IntTy::I64 | IntTy::U64 => 64,
    }
}

/// Maps an AE [`IntTy`] to its WebAssembly [`ValType`] under `Wasm32Unknown`.
pub(crate) const fn int_to_valtype(int_ty: IntTy) -> ValType {
    match int_bits(int_ty) {
        64 => ValType::I64,
        _ => ValType::I32,
    }
}

/// Emits a canonical constant for `int_ty` (sign-extended for signed narrow
/// integers, zero-extended for unsigned narrow integers).
pub(crate) fn emit_int_const(int_ty: IntTy, val: i128, instrs: &mut Vec<WasmInstr>) {
    match int_ty {
        IntTy::I8 => instrs.push(WasmInstr::I32Const(i32::from(val as i8))),
        IntTy::U8 => instrs.push(WasmInstr::I32Const(i32::from(val as u8))),
        IntTy::I16 => instrs.push(WasmInstr::I32Const(i32::from(val as i16))),
        IntTy::U16 => instrs.push(WasmInstr::I32Const(i32::from(val as u16))),
        IntTy::I32 | IntTy::U32 | IntTy::Isize | IntTy::Usize => {
            instrs.push(WasmInstr::I32Const(val as i32));
        }
        IntTy::I64 | IntTy::U64 => {
            instrs.push(WasmInstr::I64Const(val as i64));
        }
    }
}

/// Normalizes an `i32` value on top of the WASM stack to the canonical
/// representation of `int_ty` (no-op for 32-bit and 64-bit types).
pub(crate) fn emit_int_normalize(int_ty: IntTy, instrs: &mut Vec<WasmInstr>) {
    match int_ty {
        IntTy::U8 => {
            instrs.push(WasmInstr::I32Const(0xFF));
            instrs.push(WasmInstr::I32And);
        }
        IntTy::U16 => {
            instrs.push(WasmInstr::I32Const(0xFFFF));
            instrs.push(WasmInstr::I32And);
        }
        IntTy::I8 => {
            instrs.push(WasmInstr::I32Const(24));
            instrs.push(WasmInstr::I32Shl);
            instrs.push(WasmInstr::I32Const(24));
            instrs.push(WasmInstr::I32ShrS);
        }
        IntTy::I16 => {
            instrs.push(WasmInstr::I32Const(16));
            instrs.push(WasmInstr::I32Shl);
            instrs.push(WasmInstr::I32Const(16));
            instrs.push(WasmInstr::I32ShrS);
        }
        IntTy::I32 | IntTy::U32 | IntTy::Isize | IntTy::Usize | IntTy::I64 | IntTy::U64 => {}
    }
}

fn emit_trap_if(instrs: &mut Vec<WasmInstr>) {
    instrs.push(WasmInstr::If(BlockType::Empty));
    instrs.push(WasmInstr::Unreachable);
    instrs.push(WasmInstr::End);
}

/// Emits checked integer `+`, `-`, `*`, `/`, or `%` reading operands from
/// `lhs_tmp` and `rhs_tmp` (using `res_tmp` as scratch) and leaving 1 result
/// on the stack.
pub(crate) fn emit_checked_int_binop(
    int_ty: IntTy,
    op: BinOp,
    lhs_tmp: u32,
    rhs_tmp: u32,
    res_tmp: u32,
    instrs: &mut Vec<WasmInstr>,
) {
    match op {
        BinOp::Div | BinOp::Rem => emit_checked_div_rem(int_ty, op, lhs_tmp, rhs_tmp, instrs),
        BinOp::Add | BinOp::Sub | BinOp::Mul => {
            if int_bits(int_ty) < 32 {
                emit_checked_narrow_arith(int_ty, op, lhs_tmp, rhs_tmp, res_tmp, instrs);
            } else if int_bits(int_ty) == 32 {
                emit_checked_i32_arith(int_ty.signed(), op, lhs_tmp, rhs_tmp, res_tmp, instrs);
            } else {
                emit_checked_i64_arith(int_ty.signed(), op, lhs_tmp, rhs_tmp, res_tmp, instrs);
            }
        }
        _ => unreachable!("emit_checked_int_binop called with non-arithmetic op {op:?}"),
    }
}

fn emit_checked_div_rem(
    int_ty: IntTy,
    op: BinOp,
    lhs_tmp: u32,
    rhs_tmp: u32,
    instrs: &mut Vec<WasmInstr>,
) {
    let is_64 = int_bits(int_ty) == 64;
    let signed = int_ty.signed();

    // Trap on rhs == 0.
    instrs.push(WasmInstr::LocalGet(rhs_tmp));
    instrs.push(if is_64 { WasmInstr::I64Eqz } else { WasmInstr::I32Eqz });
    emit_trap_if(instrs);

    // Trap on signed INT_MIN / -1 and INT_MIN % -1.
    if signed {
        instrs.push(WasmInstr::LocalGet(lhs_tmp));
        if is_64 {
            instrs.push(WasmInstr::I64Const(i64::MIN));
            instrs.push(WasmInstr::I64Eq);
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I64Const(-1));
            instrs.push(WasmInstr::I64Eq);
            instrs.push(WasmInstr::I64And);
        } else {
            let min_val = match int_ty {
                IntTy::I8 => -128,
                IntTy::I16 => -32_768,
                _ => i32::MIN,
            };
            instrs.push(WasmInstr::I32Const(min_val));
            instrs.push(WasmInstr::I32Eq);
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I32Const(-1));
            instrs.push(WasmInstr::I32Eq);
            instrs.push(WasmInstr::I32And);
        }
        emit_trap_if(instrs);
    }

    instrs.push(WasmInstr::LocalGet(lhs_tmp));
    instrs.push(WasmInstr::LocalGet(rhs_tmp));
    let instr = match (is_64, signed, op) {
        (false, true, BinOp::Div) => WasmInstr::I32DivS,
        (false, false, BinOp::Div) => WasmInstr::I32DivU,
        (false, true, BinOp::Rem) => WasmInstr::I32RemS,
        (false, false, BinOp::Rem) => WasmInstr::I32RemU,
        (true, true, BinOp::Div) => WasmInstr::I64DivS,
        (true, false, BinOp::Div) => WasmInstr::I64DivU,
        (true, true, BinOp::Rem) => WasmInstr::I64RemS,
        (true, false, BinOp::Rem) => WasmInstr::I64RemU,
        _ => unreachable!(),
    };
    instrs.push(instr);
}

fn emit_checked_narrow_arith(
    int_ty: IntTy,
    op: BinOp,
    lhs_tmp: u32,
    rhs_tmp: u32,
    res_tmp: u32,
    instrs: &mut Vec<WasmInstr>,
) {
    instrs.push(WasmInstr::LocalGet(lhs_tmp));
    instrs.push(WasmInstr::LocalGet(rhs_tmp));
    instrs.push(match op {
        BinOp::Add => WasmInstr::I32Add,
        BinOp::Sub => WasmInstr::I32Sub,
        BinOp::Mul => WasmInstr::I32Mul,
        _ => unreachable!(),
    });
    instrs.push(WasmInstr::LocalSet(res_tmp));

    match int_ty {
        IntTy::I8 => emit_signed_range_check(res_tmp, -128, 127, instrs),
        IntTy::I16 => emit_signed_range_check(res_tmp, -32_768, 32_767, instrs),
        IntTy::U8 => emit_unsigned_max_check(res_tmp, 0xFF, instrs),
        IntTy::U16 => emit_unsigned_max_check(res_tmp, 0xFFFF, instrs),
        _ => unreachable!(),
    }

    instrs.push(WasmInstr::LocalGet(res_tmp));
}

fn emit_signed_range_check(res_tmp: u32, min: i32, max: i32, instrs: &mut Vec<WasmInstr>) {
    instrs.push(WasmInstr::LocalGet(res_tmp));
    instrs.push(WasmInstr::I32Const(min));
    instrs.push(WasmInstr::I32LtS);
    instrs.push(WasmInstr::LocalGet(res_tmp));
    instrs.push(WasmInstr::I32Const(max));
    instrs.push(WasmInstr::I32GtS);
    instrs.push(WasmInstr::I32Or);
    emit_trap_if(instrs);
}

fn emit_unsigned_max_check(res_tmp: u32, max: i32, instrs: &mut Vec<WasmInstr>) {
    instrs.push(WasmInstr::LocalGet(res_tmp));
    instrs.push(WasmInstr::I32Const(max));
    instrs.push(WasmInstr::I32GtU);
    emit_trap_if(instrs);
}

fn emit_checked_i32_arith(
    signed: bool,
    op: BinOp,
    lhs_tmp: u32,
    rhs_tmp: u32,
    res_tmp: u32,
    instrs: &mut Vec<WasmInstr>,
) {
    instrs.push(WasmInstr::LocalGet(lhs_tmp));
    instrs.push(WasmInstr::LocalGet(rhs_tmp));
    instrs.push(match op {
        BinOp::Add => WasmInstr::I32Add,
        BinOp::Sub => WasmInstr::I32Sub,
        BinOp::Mul => WasmInstr::I32Mul,
        _ => unreachable!(),
    });
    instrs.push(WasmInstr::LocalSet(res_tmp));

    match (signed, op) {
        (true, BinOp::Add) => {
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::LocalGet(res_tmp));
            instrs.push(WasmInstr::I32Xor);
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::LocalGet(res_tmp));
            instrs.push(WasmInstr::I32Xor);
            instrs.push(WasmInstr::I32And);
            instrs.push(WasmInstr::I32Const(0));
            instrs.push(WasmInstr::I32LtS);
            emit_trap_if(instrs);
        }
        (true, BinOp::Sub) => {
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I32Xor);
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::LocalGet(res_tmp));
            instrs.push(WasmInstr::I32Xor);
            instrs.push(WasmInstr::I32And);
            instrs.push(WasmInstr::I32Const(0));
            instrs.push(WasmInstr::I32LtS);
            emit_trap_if(instrs);
        }
        (true, BinOp::Mul) => {
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::I64ExtendI32S);
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I64ExtendI32S);
            instrs.push(WasmInstr::I64Mul);
            instrs.push(WasmInstr::LocalGet(res_tmp));
            instrs.push(WasmInstr::I64ExtendI32S);
            instrs.push(WasmInstr::I64Ne);
            emit_trap_if(instrs);
        }
        (false, BinOp::Add) => {
            instrs.push(WasmInstr::LocalGet(res_tmp));
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::I32LtU);
            emit_trap_if(instrs);
        }
        (false, BinOp::Sub) => {
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I32LtU);
            emit_trap_if(instrs);
        }
        (false, BinOp::Mul) => {
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::I64ExtendI32U);
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I64ExtendI32U);
            instrs.push(WasmInstr::I64Mul);
            instrs.push(WasmInstr::LocalGet(res_tmp));
            instrs.push(WasmInstr::I64ExtendI32U);
            instrs.push(WasmInstr::I64Ne);
            emit_trap_if(instrs);
        }
        _ => unreachable!(),
    }

    instrs.push(WasmInstr::LocalGet(res_tmp));
}

fn emit_checked_i64_arith(
    signed: bool,
    op: BinOp,
    lhs_tmp: u32,
    rhs_tmp: u32,
    res_tmp: u32,
    instrs: &mut Vec<WasmInstr>,
) {
    instrs.push(WasmInstr::LocalGet(lhs_tmp));
    instrs.push(WasmInstr::LocalGet(rhs_tmp));
    instrs.push(match op {
        BinOp::Add => WasmInstr::I64Add,
        BinOp::Sub => WasmInstr::I64Sub,
        BinOp::Mul => WasmInstr::I64Mul,
        _ => unreachable!(),
    });
    instrs.push(WasmInstr::LocalSet(res_tmp));

    match (signed, op) {
        (true, BinOp::Add) => {
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::LocalGet(res_tmp));
            instrs.push(WasmInstr::I64Xor);
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::LocalGet(res_tmp));
            instrs.push(WasmInstr::I64Xor);
            instrs.push(WasmInstr::I64And);
            instrs.push(WasmInstr::I64Const(0));
            instrs.push(WasmInstr::I64LtS);
            emit_trap_if(instrs);
        }
        (true, BinOp::Sub) => {
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I64Xor);
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::LocalGet(res_tmp));
            instrs.push(WasmInstr::I64Xor);
            instrs.push(WasmInstr::I64And);
            instrs.push(WasmInstr::I64Const(0));
            instrs.push(WasmInstr::I64LtS);
            emit_trap_if(instrs);
        }
        (true, BinOp::Mul) => {
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I64Const(0));
            instrs.push(WasmInstr::I64Ne);
            instrs.push(WasmInstr::If(BlockType::Empty));
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::I64Const(i64::MIN));
            instrs.push(WasmInstr::I64Eq);
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I64Const(-1));
            instrs.push(WasmInstr::I64Eq);
            instrs.push(WasmInstr::I64And);
            emit_trap_if(instrs);
            instrs.push(WasmInstr::LocalGet(res_tmp));
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I64DivS);
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::I64Ne);
            emit_trap_if(instrs);
            instrs.push(WasmInstr::End);
        }
        (false, BinOp::Add) => {
            instrs.push(WasmInstr::LocalGet(res_tmp));
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::I64LtU);
            emit_trap_if(instrs);
        }
        (false, BinOp::Sub) => {
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I64LtU);
            emit_trap_if(instrs);
        }
        (false, BinOp::Mul) => {
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I64Const(0));
            instrs.push(WasmInstr::I64Ne);
            instrs.push(WasmInstr::If(BlockType::Empty));
            instrs.push(WasmInstr::LocalGet(res_tmp));
            instrs.push(WasmInstr::LocalGet(rhs_tmp));
            instrs.push(WasmInstr::I64DivU);
            instrs.push(WasmInstr::LocalGet(lhs_tmp));
            instrs.push(WasmInstr::I64Ne);
            emit_trap_if(instrs);
            instrs.push(WasmInstr::End);
        }
        _ => unreachable!(),
    }

    instrs.push(WasmInstr::LocalGet(res_tmp));
}

/// Emits checked integer negation reading from `val_tmp` and leaving 1 result
/// on the stack.
pub(crate) fn emit_checked_int_neg(
    int_ty: IntTy,
    val_tmp: u32,
    instrs: &mut Vec<WasmInstr>,
) {
    let is_64 = int_bits(int_ty) == 64;
    if int_ty.signed() {
        instrs.push(WasmInstr::LocalGet(val_tmp));
        if is_64 {
            instrs.push(WasmInstr::I64Const(i64::MIN));
            instrs.push(WasmInstr::I64Eq);
        } else {
            let min_val = match int_ty {
                IntTy::I8 => -128,
                IntTy::I16 => -32_768,
                _ => i32::MIN,
            };
            instrs.push(WasmInstr::I32Const(min_val));
            instrs.push(WasmInstr::I32Eq);
        }
        emit_trap_if(instrs);
    } else {
        instrs.push(WasmInstr::LocalGet(val_tmp));
        if is_64 {
            instrs.push(WasmInstr::I64Const(0));
            instrs.push(WasmInstr::I64Ne);
        } else {
            instrs.push(WasmInstr::I32Const(0));
            instrs.push(WasmInstr::I32Ne);
        }
        emit_trap_if(instrs);
    }

    if is_64 {
        instrs.push(WasmInstr::I64Const(0));
        instrs.push(WasmInstr::LocalGet(val_tmp));
        instrs.push(WasmInstr::I64Sub);
    } else {
        instrs.push(WasmInstr::I32Const(0));
        instrs.push(WasmInstr::LocalGet(val_tmp));
        instrs.push(WasmInstr::I32Sub);
    }
}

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
