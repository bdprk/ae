//! Operand, rvalue, unary/binary operator, and cast evaluation.

use ae_ty::{FloatTy, IntTy, TyKind};

use crate::ir::{AggregateKind, BasicBlockId, BinOp, CastKind, ConstValue, Operand, Rvalue, UnOp};
use crate::opt::eval_int_binop;

use super::place::{read_place, take_ref};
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
            Ok(MirValue::String(unescape_ae_str(s)))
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
                MirValue::Array(elems) => Ok(MirValue::i64(elems.len() as i64)),
                MirValue::String(s) => Ok(MirValue::i64(s.len() as i64)),
                MirValue::Vector(elems) => Ok(MirValue::i64(elems.borrow().len() as i64)),
                MirValue::Slice { len, .. } => Ok(MirValue::i64(len as i64)),
                MirValue::Map(entries) => Ok(MirValue::i64(entries.borrow().len() as i64)),
                MirValue::Alias(_) | MirValue::Owner(_) => {
                    let peeled = val.peel();
                    match peeled {
                        MirValue::Array(elems) => Ok(MirValue::i64(elems.len() as i64)),
                        MirValue::String(s) => Ok(MirValue::i64(s.len() as i64)),
                        MirValue::Vector(elems) => Ok(MirValue::i64(elems.borrow().len() as i64)),
                        MirValue::Slice { len, .. } => Ok(MirValue::i64(len as i64)),
                        MirValue::Map(entries) => Ok(MirValue::i64(entries.borrow().len() as i64)),
                        other => Err(MirEvalError::TypeMismatch {
                            block,
                            detail: format!("Rvalue::Len requires array, string, vector or map, found {other:?}"),
                        }),
                    }
                }
                _ => Err(MirEvalError::TypeMismatch {
                    block,
                    detail: format!("Rvalue::Len requires array or string, found {val:?}"),
                }),
            }
        }
        Rvalue::Discriminant(place) => {
            let val = read_place(block, place, slots)?;
            match val.peel() {
                MirValue::Enum { variant, .. } => Ok(MirValue::Int(variant as i128, IntTy::I64)),
                other => Err(MirEvalError::TypeMismatch {
                    block,
                    detail: format!("Rvalue::Discriminant requires enum, found {other:?}"),
                }),
            }
        }
        Rvalue::Ref { place, .. } | Rvalue::AddressOf(place) => take_ref(block, place, slots),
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
    let lhs = lhs.peel();
    let rhs = rhs.peel();
    match (lhs, rhs) {
        (MirValue::Int(a, ity), MirValue::Int(b, rty))
            if ity == rty || op.is_comparison() || matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr) => {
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
            if matches!(op, BinOp::Shl | BinOp::Shr)
                && (b < 0 || b >= i128::from(ity.bits()))
            {
                return Err(MirEvalError::Trap {
                    block,
                    message: "shift count out of range".to_string(),
                });
            }
            let res = eval_int_binop(op, a, b, ity).map_err(|detail| {
                MirEvalError::IntegerOverflow {
                    block,
                    detail: detail.to_string(),
                }
            })?;
            Ok(MirValue::Int(res, ity))
        }
        (MirValue::String(a), MirValue::String(b)) if op.is_comparison() => {
            let cmp = match op {
                BinOp::Eq => a == b,
                BinOp::Ne => a != b,
                BinOp::Lt => a < b,
                BinOp::Le => a <= b,
                BinOp::Gt => a > b,
                BinOp::Ge => a >= b,
                _ => unreachable!(),
            };
            Ok(MirValue::Bool(cmp))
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
            if matches!(op, BinOp::Div | BinOp::Rem) && b == 0.0 {
                return Err(MirEvalError::Trap {
                    block,
                    message: match fty {
                        FloatTy::F32 => "f32 division by zero".to_string(),
                        FloatTy::F64 => "f64 division by zero".to_string(),
                    },
                });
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
    if matches!(target_ty, TyKind::Ptr(_) | TyKind::PtrMut(_)) {
        return Ok(match val {
            MirValue::Ptr { .. } => val,
            MirValue::Alias(cell) | MirValue::Owner(cell) => MirValue::ptr(
                std::rc::Rc::new(std::cell::RefCell::new(vec![cell.borrow().peel()])),
                0,
            ),
            other => other,
        });
    }
    match (kind, val.peel(), target_ty) {
        (CastKind::Misc, MirValue::Int(v, _), TyKind::Int(target))
        | (CastKind::IntToInt, MirValue::Int(v, _), TyKind::Int(target)) => {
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
            float_to_int(block, f, target)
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
                .ok_or_else(|| MirEvalError::Trap {
                    block,
                    message: "invalid Unicode scalar value".to_string(),
                })?;
            Ok(MirValue::Char(ch))
        }
        (_, MirValue::Alias(cell) | MirValue::Owner(cell), TyKind::Ptr(_) | TyKind::PtrMut(_)) => {
            Ok(MirValue::ptr(
                std::rc::Rc::new(std::cell::RefCell::new(vec![cell.borrow().clone()])),
                0,
            ))
        }
        (_, other, TyKind::Ptr(_) | TyKind::PtrMut(_)) => Ok(other),
        (kind, other, ty) => Err(MirEvalError::UnsupportedFeature {
            block,
            detail: format!("unsupported cast {kind:?} from {other:?} to {ty:?}"),
        }),
    }
}

fn float_to_int(
    block: BasicBlockId,
    value: f64,
    target: IntTy,
) -> Result<MirValue, MirEvalError> {
    let (low, high) = match target {
        IntTy::I8 => (-129.0, 128.0),
        IntTy::U8 => (-1.0, 256.0),
        IntTy::I16 => (-32769.0, 32768.0),
        IntTy::U16 => (-1.0, 65536.0),
        IntTy::I32 => (-2147483649.0, 2147483648.0),
        IntTy::U32 => (-1.0, 4294967296.0),
        IntTy::I64 | IntTy::Isize => (-9223372036854775808.0, 9223372036854775808.0),
        IntTy::U64 | IntTy::Usize => (-1.0, 18446744073709551616.0),
    };
    if !value.is_finite() || value <= low || value >= high {
        return Err(MirEvalError::Trap {
            block,
            message: "float-to-integer cast out of range".to_string(),
        });
    }
    let bits = target.bits();
    let casted = if target.signed() {
        let raw = value as i64;
        let unused = 64 - bits;
        i128::from((raw << unused) >> unused)
    } else if value < 0.0 {
        0
    } else {
        let raw = value as u64;
        let mask = (1i128 << bits) - 1;
        i128::from(raw) & mask
    };
    Ok(MirValue::Int(casted, target))
}

fn unescape_ae_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('0') => out.push('\0'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}
