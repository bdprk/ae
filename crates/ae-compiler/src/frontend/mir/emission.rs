//! Extract ordered statement effects after CFG fusion and drop elaboration.
use super::{CfgTerminator, MirBlock, MirOperand, MirPlace, MirRvalue, Statement, Type};

use crate::frontend::{Expr, IntTy, Printed};
use std::rc::Rc;

type Slots = Vec<(usize, Type)>;

#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum MirStmt {
    Releases(Slots),
    PrintInt(i64),
    PrintBool(bool),
    PrintChar(char),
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
            MirRvalue::Intrinsic("print_scalar" | "print" | "releases" | "reset_tokens" | "advance_tokens", ..) => Some((&binding.target, &binding.rvalue)),
            _ => None,
        });
        let mismatch = || format!("internal: inconsistent MIR releases in block {}", block.id);
        let mut plan = Self::default();
        let mut offset = 0;
        for stmt in &block.statements {
            let effect = match stmt {
                Statement::Print(Printed::Text(expected)) => {
                    let mismatch = || format!("internal: inconsistent MIR print in block {}", block.id);
                    let Some((_, MirRvalue::Intrinsic("print", operands, Type::Int(IntTy::I64)))) = effects.next() else {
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
                Statement::Print(Printed::Expr(expr @ (Expr::Number(_) | Expr::BoolLit(_) | Expr::CharLit(_)))) => {
                    let mismatch = || format!("internal: inconsistent MIR print_scalar in block {}", block.id);
                    let Some((MirPlace::Temp(_, target), MirRvalue::Intrinsic("print_scalar", args, ty)))
                        = effects.next() else {
                        return Err(mismatch());
                    };
                    if target != ty {
                        return Err(mismatch());
                    }
                    match (expr, args.as_slice(), ty) {
                        (Expr::Number(n), [MirOperand::Int(v)], Type::Int(IntTy::I64))
                            if n == v => MirStmt::PrintInt(*v),
                        (Expr::BoolLit(b), [MirOperand::Bool(v)], Type::Bool)
                            if b == v => MirStmt::PrintBool(*v),
                        (Expr::CharLit(c), [MirOperand::Char(v)], Type::Char)
                            if c == v => MirStmt::PrintChar(*v),
                        _ => return Err(mismatch()),
                    }
                }
                Statement::Frees(expected) => {
                    let Some((_, MirRvalue::Intrinsic("releases", operands, _))) = effects.next() else {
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
                    let Some((_, MirRvalue::Intrinsic("reset_tokens", operands, _))) = effects.next() else {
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
                    let Some((_, MirRvalue::Intrinsic("advance_tokens", operands, _))) = effects.next() else {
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
            stmt, Statement::Print(Printed::Expr(Expr::Number(_) | Expr::BoolLit(_) | Expr::CharLit(_)))
                | Statement::Print(Printed::Text(_)) | Statement::Frees(_) | Statement::ResetTokens(..) | Statement::AdvanceTokens(..)
        ));
        Ok(plan)
    }
}
