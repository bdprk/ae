use super::*;
use crate::frontend::cfg::CfgTerminator;
use crate::frontend::mir::{AssertCond, BlockEmission, CallArg, CallCallee, MirStmt, MirValue, StrReadOperand, TempExpr};
use crate::frontend::FloatTy;

mod chains;
mod core;
mod stores;
mod values;


pub(super) fn lowered(terminator: CfgTerminator) -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let statements = vec![
        Statement::Frees(vec![(3, Type::String)]),
        Statement::Declare(5, Expr::Variable(9, Type::String, 1, 1)),
        Statement::Frees(vec![(7, Type::String), (6, Type::String)]),
    ];
    lower(terminator, statements, &mut lowering)
}

pub(super) fn lower(terminator: CfgTerminator, statements: Vec<Statement>, lowering: &mut MirLowering<'_>) -> MirBlock {
    let mut bindings: Vec<MirBinding> = vec![];
    for (index, stmt) in statements.iter().enumerate() {
        let start = bindings.len();
        lower_statement(stmt, &mut bindings, lowering);
        for binding in &mut bindings[start..] {
            binding.owner = index;
        }
    }
    MirBlock { id: 0, statements, bindings, terminator }
}

