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
            // Both comparison results are i32, even for i64 operands.
            instrs.push(WasmInstr::I32And);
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
            // Both comparison results are i32, even for i64 operands.
            instrs.push(WasmInstr::I32And);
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

mod operators;
pub(crate) use operators::*;
