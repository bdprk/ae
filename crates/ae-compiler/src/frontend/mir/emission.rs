//! Extract standalone cleanup effects after CFG fusion and drop elaboration.
use super::{CfgTerminator, MirBlock, MirOperand, MirPlace, MirRvalue, Statement, Type};

type Slots = Vec<(usize, Type)>;

#[derive(Default)]
pub(in crate::frontend) struct BlockEmission {
    // Each offset counts preceding fallback statements. Equal offsets preserve
    // the order of consecutive cleanup lists.
    pub(in crate::frontend) releases: Vec<(usize, Slots)>,
    pub(in crate::frontend) deferred: Slots,
}

impl BlockEmission {
    pub(super) fn prepare(block: &mut MirBlock) -> Result<Self, String> {
        let mut releases = block.bindings.iter().filter_map(|binding| match &binding.rvalue {
            MirRvalue::Intrinsic("releases", operands, _) => Some(operands),
            _ => None,
        });
        let mismatch = || format!("internal: inconsistent MIR releases in block {}", block.id);
        let mut plan = Self::default();
        let mut offset = 0;
        for stmt in &block.statements {
            let Statement::Frees(expected) = stmt else {
                offset += 1;
                continue;
            };
            let operands = releases.next().ok_or_else(mismatch)?;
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
            plan.releases.push((offset, slots));
        }
        if releases.next().is_some() {
            return Err(mismatch());
        }
        // The terminator may move out of a slot in the final list.
        if matches!(block.terminator, CfgTerminator::Return(_) | CfgTerminator::Exit(_))
            && plan.releases.last().is_some_and(|(end, _)| *end == offset)
        {
            plan.deferred = plan.releases.pop().unwrap().1;
        }
        block.statements.retain(|stmt| !matches!(stmt, Statement::Frees(_)));
        Ok(plan)
    }
}
