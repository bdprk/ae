//! Extract ordered statement effects after CFG fusion and drop elaboration.
use super::{CfgTerminator, MirBlock, MirOperand, MirPlace, MirRvalue, Statement, Type};

use crate::frontend::{IntTy, Printed};
use std::rc::Rc;

type Slots = Vec<(usize, Type)>;

#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum MirStmt {
    Releases(Slots),
    PrintText(Rc<str>),
    ResetTokens { cursor: usize, iteration: usize },
    AdvanceTokens { cursor: usize, element: usize, advanced: usize },
}

#[derive(Default)]
pub(in crate::frontend) struct BlockEmission {
    // Each offset counts preceding fallback statements. Equal offsets preserve
    // the order of consecutive effects.
    pub(in crate::frontend) effects: Vec<(usize, MirStmt)>,
    pub(in crate::frontend) deferred: Slots,
}

impl BlockEmission {
    pub(super) fn prepare(block: &mut MirBlock) -> Result<Self, String> {
        let mut effects = block.bindings.iter().filter_map(|binding| match &binding.rvalue {
            MirRvalue::Intrinsic("print" | "releases" | "reset_tokens" | "advance_tokens", ..) => Some(&binding.rvalue),
            _ => None,
        });
        let mismatch = || format!("internal: inconsistent MIR releases in block {}", block.id);
        let mut plan = Self::default();
        let mut offset = 0;
        for stmt in &block.statements {
            let effect = match stmt {
                Statement::Print(Printed::Text(expected)) => {
                    let mismatch = || format!("internal: inconsistent MIR print in block {}", block.id);
                    let Some(MirRvalue::Intrinsic("print", operands, Type::Int(IntTy::I64))) = effects.next() else {
                        return Err(mismatch());
                    };
                    let [MirOperand::Str(text, 0, 0)] = operands.as_slice() else {
                        return Err(mismatch());
                    };
                    if text.as_ref() != expected.as_str() {
                        return Err(mismatch());
                    }
                    MirStmt::PrintText(Rc::clone(text))
                }
                Statement::Frees(expected) => {
                    let Some(MirRvalue::Intrinsic("releases", operands, _)) = effects.next() else {
                        return Err(mismatch());
                    };
                    let mut slots = Vec::with_capacity(operands.len());
                    for operand in operands {
                        let MirOperand::Place(MirPlace::Local(id, ty)) = operand else {
                            return Err(mismatch());
                        };
                        slots.push((*id, *ty));
                    }
                    if &slots != expected {
                        return Err(mismatch());
                    }
                    MirStmt::Releases(slots)
                }
                Statement::ResetTokens(source, dest) => {
                    let mismatch = || format!("internal: inconsistent MIR reset_tokens in block {}", block.id);
                    let Some(MirRvalue::Intrinsic("reset_tokens", operands, _)) = effects.next() else {
                        return Err(mismatch());
                    };
                    // Lowering puts the destination first.
                    use MirOperand::Place;
                    use MirPlace::Local;
                    let [Place(Local(iteration, Type::Tokens)), Place(Local(cursor, Type::Tokens))]
                        = operands.as_slice() else {
                        return Err(mismatch());
                    };
                    if (cursor, iteration) != (source, dest) {
                        return Err(mismatch());
                    }
                    MirStmt::ResetTokens { cursor: *cursor, iteration: *iteration }
                }
                // The outer source is used by move analysis only.
                Statement::AdvanceTokens(_, source, elem, flag) => {
                    let mismatch = || format!("internal: inconsistent MIR advance_tokens in block {}", block.id);
                    let Some(MirRvalue::Intrinsic("advance_tokens", operands, _)) = effects.next() else {
                        return Err(mismatch());
                    };
                    use MirOperand::Place;
                    use MirPlace::Local;
                    let [
                        Place(Local(cursor, Type::Tokens)),
                        Place(Local(element, Type::StrView)),
                        Place(Local(advanced, Type::Bool)),
                    ] = operands.as_slice() else {
                        return Err(mismatch());
                    };
                    if (cursor, element, advanced) != (source, elem, flag) {
                        return Err(mismatch());
                    }
                    MirStmt::AdvanceTokens {
                        cursor: *cursor,
                        element: *element,
                        advanced: *advanced,
                    }
                }
                _ => {
                    offset += 1;
                    continue;
                }
            };
            plan.effects.push((offset, effect));
        }
        if effects.next().is_some() {
            return Err(mismatch());
        }
        // Only a final cleanup can move past evaluation of the terminator.
        if matches!(block.terminator, CfgTerminator::Return(_) | CfgTerminator::Exit(_))
            && matches!(plan.effects.last(), Some((end, MirStmt::Releases(_))) if *end == offset)
        {
            if let Some((_, MirStmt::Releases(slots))) = plan.effects.pop() {
                plan.deferred = slots;
            }
        }
        block.statements.retain(|stmt| !matches!(
            stmt, Statement::Print(Printed::Text(_)) | Statement::Frees(_) | Statement::ResetTokens(..) | Statement::AdvanceTokens(..)
        ));
        Ok(plan)
    }
}
