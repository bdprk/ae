use super::*;
use crate::frontend::cfg::CfgTerminator;
use crate::frontend::mir::{BlockEmission, MirStmt};

fn lowered(terminator: CfgTerminator) -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let statements = vec![
        Statement::Frees(vec![(3, Type::String)]),
        Statement::Declare(5, Expr::Number(0)),
        Statement::Frees(vec![(7, Type::String), (6, Type::String)]),
    ];
    lower(terminator, statements, &mut lowering)
}

fn lower(terminator: CfgTerminator, statements: Vec<Statement>, lowering: &mut MirLowering<'_>) -> MirBlock {
    let mut bindings = vec![];
    for stmt in &statements {
        lower_statement(stmt, &mut bindings, lowering);
    }
    MirBlock { id: 0, statements, bindings, terminator }
}

#[test]
fn cleanup_keeps_order_around_fallback_statements() {
    let mut block = lowered(CfgTerminator::Goto(0));
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(matches!(block.statements.as_slice(), [Statement::Declare(5, _)]));
    assert_eq!(plan.effects, vec![
        (0, MirStmt::Releases(vec![(3, Type::String)])),
        (1, MirStmt::Releases(vec![(7, Type::String), (6, Type::String)])),
    ]);
    assert!(plan.deferred.is_empty());
}

#[test]
fn only_return_and_exit_defer_the_last_cleanup() {
    for end in [CfgTerminator::Return(Expr::Number(0)), CfgTerminator::Exit(Expr::Number(0))] {
        let mut block = lowered(end);
        let plan = BlockEmission::prepare(&mut block).unwrap();
        assert_eq!(plan.effects, vec![(0, MirStmt::Releases(vec![(3, Type::String)]))]);
        assert_eq!(plan.deferred, vec![(7, Type::String), (6, Type::String)]);
    }
}

#[test]
fn missing_release_binding_is_rejected() {
    let mut block = lowered(CfgTerminator::Goto(0));
    block.bindings.pop();
    assert!(BlockEmission::prepare(&mut block).is_err());
}

fn reset_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::ResetTokens(2, 4),
        Statement::Declare(5, Expr::Number(0)),
        Statement::Frees(vec![(3, Type::String)]),
        Statement::ResetTokens(6, 7),
    ], &mut lowering)
}

#[test]
fn reset_after_cleanup_prevents_deferral() {
    let mut block = reset_block();
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(matches!(block.statements.as_slice(), [Statement::Declare(5, _)]));
    assert_eq!(plan.effects, vec![
        (0, MirStmt::ResetTokens { cursor: 2, iteration: 4 }),
        (1, MirStmt::Releases(vec![(3, Type::String)])),
        (1, MirStmt::ResetTokens { cursor: 6, iteration: 7 }),
    ]);
    assert!(plan.deferred.is_empty());
}

#[test]
fn reversed_reset_operands_are_rejected_before_extraction() {
    let mut block = reset_block();
    let MirRvalue::Intrinsic(_, args, _) = &mut block.bindings[0].rvalue else {
        panic!("expected reset intrinsic");
    };
    args.swap(0, 1);
    assert!(BlockEmission::prepare(&mut block).is_err());
    assert_eq!(block.statements.len(), 4);
}
