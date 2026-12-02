//! Operand, rvalue, unary/binary operator, and cast evaluation.

use ae_ty::{FloatTy, IntTy, TyKind};

use crate::ir::{AggregateKind, BasicBlockId, BinOp, CastKind, ConstValue, Operand, Rvalue, UnOp};
use crate::opt::eval_int_binop;

use super::place::read_place;
use super::{LocalSlot, MirEvalError, MirValue};

pub(super) fn eval_operand(
    block: BasicBlockId,
    op: &Operand,
    slots: &mut [LocalSlot],
) -> Result<MirValue, MirEvalError> {
    match op {
        Operand::Copy(place) => read_place(block, place, slots),
        Operand::Move(place) => {
            let val = read_place(block, place, slots)?;
            if place.projection.is_empty() {
                slots[place.local.index()] = LocalSlot::Moved;
            }
            Ok(val)
        }
        Operand::Constant(c) => eval_constant(block, &c.value, c.ty),
    }
}

fn eval_constant(
    block: BasicBlockId,
    value: &ConstValue,
    ty: TyKind,
) -> Result<MirValue, MirEvalError> {
    match (value, ty) {
        (ConstValue::Unit, TyKind::Unit) => Ok(MirValue::Unit),
        (ConstValue::Bool(b), TyKind::Bool) => Ok(MirValue::Bool(*b)),
        (ConstValue::Char(ch), TyKind::Char) => Ok(MirValue::Char(*ch)),
        (ConstValue::Int(v), TyKind::Int(ity)) => Ok(MirValue::Int(*v, ity)),
        (ConstValue::Float(f), TyKind::Float(fty)) => Ok(MirValue::Float(f.to_f64(), fty)),
        (ConstValue::String(s), TyKind::String | TyKind::StrView) => {
            Ok(MirValue::String(s.clone()))
        }
        (ConstValue::FnDef(def), TyKind::Fn(_) | TyKind::Closure(_)) => Ok(MirValue::FnDef(*def)),
        _ => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("constant {value:?} incompatible with type {ty:?}"),
        }),
    }
}

pub(super) fn eval_rvalue(
    block: BasicBlockId,
    rvalue: &Rvalue,
    slots: &mut [LocalSlot],
) -> Result<MirValue, MirEvalError> {
    match rvalue {
        Rvalue::Use(op) => eval_operand(block, op, slots),
        Rvalue::UnaryOp(op, operand) => {
            let val = eval_operand(block, operand, slots)?;
            eval_unary(block, *op, val)
        }
        Rvalue::BinaryOp(op, lhs, rhs) => {
            let lval = eval_operand(block, lhs, slots)?;
            let rval = eval_operand(block, rhs, slots)?;
            eval_binary(block, *op, lval, rval)
        }
        Rvalue::Cast(kind, operand, target_ty) => {
            let val = eval_operand(block, operand, slots)?;
            eval_cast(block, *kind, val, *target_ty)
        }
        Rvalue::Aggregate(kind, ops) => {
            let mut fields = Vec::with_capacity(ops.len());
            for op in ops {
                fields.push(eval_operand(block, op, slots)?);
            }
            Ok(match kind {
                AggregateKind::Tuple => MirValue::Tuple(fields),
                AggregateKind::Array(_, _) => MirValue::Array(fields),
                AggregateKind::Enum(def_id, variant) => MirValue::Enum {
                    def_id: *def_id,
                    variant: *variant,
                    fields,
                },
                AggregateKind::Struct(_) | AggregateKind::Closure(_) => MirValue::Aggregate {
                    kind: *kind,
                    fields,
                },
            })
        }
        Rvalue::Len(place) => {
            let val = read_place(block, place, slots)?;
            match val {
                MirValue::Array(elems) => Ok(MirValue::usize(elems.len())),
                MirValue::String(s) => Ok(MirValue::usize(s.len())),
                _ => Err(MirEvalError::TypeMismatch {
                    block,
                    detail: format!("Rvalue::Len requires array or string, found {val:?}"),
                }),
            }
        }
        Rvalue::Discriminant(place) => {
            let val = read_place(block, place, slots)?;
            match val {
                MirValue::Enum { variant, .. } => Ok(MirValue::Int(variant as i128, IntTy::I64)),
                _ => Err(MirEvalError::TypeMismatch {
                    block,
                    detail: format!("Rvalue::Discriminant requires enum, found {val:?}"),
                }),
            }
        }
        Rvalue::Ref { .. } | Rvalue::AddressOf(_) => Err(MirEvalError::UnsupportedFeature {
            block,
            detail: "Rvalue::Ref/AddressOf is not supported in pure MIR eval".to_string(),
        }),
    }
}

fn eval_unary(block: BasicBlockId, op: UnOp, val: MirValue) -> Result<MirValue, MirEvalError> {
    match (op, val) {
        (UnOp::Not, MirValue::Bool(b)) => Ok(MirValue::Bool(!b)),
        (UnOp::Not, MirValue::Int(v, ity)) => {
            let res = if ity.signed() {
                !v
            } else {
                (!v) & ((1i128 << ity.bits()) - 1)
            };
            Ok(MirValue::Int(res, ity))
        }
        (UnOp::Neg, MirValue::Int(v, ity)) if ity.signed() => {
            let neg = v.checked_neg().filter(|n| ity.contains(*n)).ok_or_else(|| {
                MirEvalError::IntegerOverflow {
                    block,
                    detail: format!("negation overflow on {v}"),
                }
            })?;
            Ok(MirValue::Int(neg, ity))
        }
        (UnOp::Neg, MirValue::Float(f, fty)) => {
            let res = match fty {
                FloatTy::F32 => f64::from(-(f as f32)),
                FloatTy::F64 => -f,
            };
            Ok(MirValue::Float(res, fty))
        }
        (op, other) => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("invalid unary op {op:?} for {other:?}"),
        }),
    }
}

fn eval_binary(
    block: BasicBlockId,
    op: BinOp,
    lhs: MirValue,
    rhs: MirValue,
) -> Result<MirValue, MirEvalError> {
    match (lhs, rhs) {
        (MirValue::Int(a, ity), MirValue::Int(b, rty)) if ity == rty => {
            if op.is_comparison() {
                let cmp = match op {
                    BinOp::Eq => a == b,
                    BinOp::Ne => a != b,
                    BinOp::Lt => a < b,
                    BinOp::Le => a <= b,
                    BinOp::Gt => a > b,
                    BinOp::Ge => a >= b,
                    _ => unreachable!(),
                };
                return Ok(MirValue::Bool(cmp));
            }
            if op == BinOp::Div && b == 0 {
                return Err(MirEvalError::DivisionByZero { block });
            }
            if op == BinOp::Rem && b == 0 {
                return Err(MirEvalError::RemainderByZero { block });
            }
            let res = eval_int_binop(op, a, b, ity).map_err(|detail| {
                MirEvalError::IntegerOverflow {
                    block,
                    detail: detail.to_string(),
                }
            })?;
            Ok(MirValue::Int(res, ity))
        }
        (MirValue::Bool(a), MirValue::Bool(b)) => {
            let res = match op {
                BinOp::BitAnd => a & b,
                BinOp::BitOr => a | b,
                BinOp::BitXor => a ^ b,
                BinOp::Eq => a == b,
                BinOp::Ne => a != b,
                BinOp::Lt => !a & b,
                BinOp::Le => a <= b,
                BinOp::Gt => a & !b,
                BinOp::Ge => a >= b,
                _ => {
                    return Err(MirEvalError::TypeMismatch {
                        block,
                        detail: format!("invalid binary op {op:?} on Bool"),
                    });
                }
            };
            Ok(MirValue::Bool(res))
        }
        (MirValue::Char(a), MirValue::Char(b)) => {
            let res = match op {
                BinOp::Eq => a == b,
                BinOp::Ne => a != b,
                BinOp::Lt => a < b,
                BinOp::Le => a <= b,
                BinOp::Gt => a > b,
                BinOp::Ge => a >= b,
                _ => {
                    return Err(MirEvalError::TypeMismatch {
                        block,
                        detail: format!("invalid binary op {op:?} on Char"),
                    });
                }
            };
            Ok(MirValue::Bool(res))
        }
        (MirValue::Float(a, fty), MirValue::Float(b, rty)) if fty == rty => {
            if op.is_comparison() {
                let cmp = match op {
                    BinOp::Eq => a == b,
                    BinOp::Ne => a != b,
                    BinOp::Lt => a < b,
                    BinOp::Le => a <= b,
                    BinOp::Gt => a > b,
                    BinOp::Ge => a >= b,
                    _ => unreachable!(),
                };
                return Ok(MirValue::Bool(cmp));
            }
            let res = match fty {
                FloatTy::F32 => {
                    let (fa, fb) = (a as f32, b as f32);
                    let r = match op {
                        BinOp::Add => fa + fb,
                        BinOp::Sub => fa - fb,
                        BinOp::Mul => fa * fb,
                        BinOp::Div => fa / fb,
                        BinOp::Rem => fa % fb,
                        _ => {
                            return Err(MirEvalError::TypeMismatch {
                                block,
                                detail: format!("invalid binary op {op:?} on Float"),
                            });
                        }
                    };
                    f64::from(r)
                }
                FloatTy::F64 => match op {
                    BinOp::Add => a + b,
                    BinOp::Sub => a - b,
                    BinOp::Mul => a * b,
                    BinOp::Div => a / b,
                    BinOp::Rem => a % b,
                    _ => {
                        return Err(MirEvalError::TypeMismatch {
                            block,
                            detail: format!("invalid binary op {op:?} on Float"),
                        });
                    }
                },
            };
            Ok(MirValue::Float(res, fty))
        }
        (l, r) => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("incompatible operands for {op:?}: {l:?} and {r:?}"),
        }),
    }
}

fn eval_cast(
    block: BasicBlockId,
    kind: CastKind,
    val: MirValue,
    target_ty: TyKind,
) -> Result<MirValue, MirEvalError> {
    match (kind, val, target_ty) {
        (CastKind::IntToInt, MirValue::Int(v, _), TyKind::Int(target)) => {
            let bits = target.bits();
            let casted = if target.signed() {
                let unused = 64 - bits;
                i128::from(((v as i64) << unused) >> unused)
            } else {
                let mask = (1i128 << bits) - 1;
                v & mask
            };
            Ok(MirValue::Int(casted, target))
        }
        (CastKind::IntToFloat, MirValue::Int(v, _), TyKind::Float(target)) => {
            let f = match target {
                FloatTy::F32 => f64::from(v as f32),
                FloatTy::F64 => v as f64,
            };
            Ok(MirValue::Float(f, target))
        }
        (CastKind::FloatToInt, MirValue::Float(f, _), TyKind::Int(target)) => {
            let bits = target.bits();
            let casted = if target.signed() {
                let raw = f as i64;
                let unused = 64 - bits;
                i128::from((raw << unused) >> unused)
            } else {
                let raw = f as u64;
                let mask = (1i128 << bits) - 1;
                i128::from(raw) & mask
            };
            Ok(MirValue::Int(casted, target))
        }
        (CastKind::FloatToFloat, MirValue::Float(f, _), TyKind::Float(target)) => {
            let casted = match target {
                FloatTy::F32 => f64::from(f as f32),
                FloatTy::F64 => f,
            };
            Ok(MirValue::Float(casted, target))
        }
        (CastKind::Misc, MirValue::Bool(b), TyKind::Int(target)) => {
            Ok(MirValue::Int(i128::from(b), target))
        }
        (CastKind::Misc, MirValue::Char(ch), TyKind::Int(target)) => {
            Ok(MirValue::Int(i128::from(ch as u32), target))
        }
        (CastKind::Misc, MirValue::Int(v, _), TyKind::Char) => {
            let ch = u32::try_from(v)
                .ok()
                .and_then(char::from_u32)
                .ok_or_else(|| MirEvalError::TypeMismatch {
                    block,
                    detail: format!("invalid char codepoint {v}"),
                })?;
            Ok(MirValue::Char(ch))
        }
        (kind, other, ty) => Err(MirEvalError::UnsupportedFeature {
            block,
            detail: format!("unsupported cast {kind:?} from {other:?} to {ty:?}"),
        }),
    }
}
