//! Statement execution and terminator helpers for the pure MIR evaluator.

use crate::ir::{AssertMessage, BasicBlockId, StatementKind};

use super::ops::eval_rvalue;
use super::place::{drop_place, write_place};
use super::{LocalSlot, MirEvalError, MirValue};

pub(super) fn format_assert_message(msg: &AssertMessage) -> String {
    match msg {
        AssertMessage::BoundsCheck { .. } => "index out of bounds".to_string(),
        AssertMessage::DivisionByZero(_) => "attempt to divide by zero".to_string(),
        AssertMessage::RemainderByZero(_) => "attempt to calculate remainder with zero".to_string(),
        AssertMessage::Overflow(op, _, _) => format!("attempt to compute {op:?} with overflow"),
        AssertMessage::Custom(s) => s.clone(),
    }
}

pub(super) fn exec_statement(
    block: BasicBlockId,
    kind: &StatementKind,
    slots: &mut [LocalSlot],
) -> Result<(), MirEvalError> {
    match kind {
        StatementKind::Assign(place, rvalue) => {
            let val = eval_rvalue(block, rvalue, slots)?;
            write_place(block, place, val, slots)
        }
        StatementKind::StorageLive(local) | StatementKind::StorageDead(local) => {
            slots[local.index()] = LocalSlot::Uninit;
            Ok(())
        }
        StatementKind::SetDiscriminant {
            place,
            variant_index,
        } => {
            let slot = &mut slots[place.local.index()];
            match slot {
                LocalSlot::Uninit => Err(MirEvalError::UninitializedRead {
                    block,
                    local: place.local,
                }),
                LocalSlot::Moved => Err(MirEvalError::UseAfterMove {
                    block,
                    local: place.local,
                }),
                LocalSlot::Init(val) => {
                    if let MirValue::Enum { variant, .. } = val {
                        *variant = *variant_index;
                        Ok(())
                    } else {
                        Err(MirEvalError::TypeMismatch {
                            block,
                            detail: "SetDiscriminant target is not an Enum".to_string(),
                        })
                    }
                }
            }
        }
        StatementKind::Drop(place) => drop_place(block, place, slots),
        StatementKind::Nop => Ok(()),
    }
}

pub(super) fn value_to_switch_key(
    block: BasicBlockId,
    val: &MirValue,
) -> Result<u128, MirEvalError> {
    match val.peel() {
        MirValue::Bool(b) => Ok(u128::from(b)),
        MirValue::Char(ch) => Ok(ch as u128),
        MirValue::Int(v, _) if v >= 0 => Ok(v as u128),
        MirValue::Int(v, _) => Ok((v as u64) as u128),
        other => Err(MirEvalError::TypeMismatch {
            block,
            detail: format!("SwitchInt discriminant must be Bool/Char/Int, found {other:?}"),
        }),
    }
}
