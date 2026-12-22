use super::*;
use crate::frontend::cfg::CfgTerminator;
use crate::frontend::mir::{AssertCond, BlockEmission, CallCallee, MirStmt, MirValue, TempExpr};
use crate::frontend::FloatTy;

fn lowered(terminator: CfgTerminator) -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let statements = vec![
        Statement::Frees(vec![(3, Type::String)]),
        Statement::Declare(5, Expr::Variable(9, Type::String, 1, 1)),
        Statement::Frees(vec![(7, Type::String), (6, Type::String)]),
    ];
    lower(terminator, statements, &mut lowering)
}

fn lower(terminator: CfgTerminator, statements: Vec<Statement>, lowering: &mut MirLowering<'_>) -> MirBlock {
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
        Statement::Declare(5, Expr::Variable(9, Type::String, 1, 1)),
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

fn advance_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Return(Expr::Number(0)), vec![
        Statement::ResetTokens(1, 2),
        Statement::Declare(5, Expr::Variable(9, Type::String, 1, 1)),
        Statement::Frees(vec![(4, Type::String)]),
        Statement::AdvanceTokens(1, 2, 5, 6),
        Statement::Frees(vec![(7, Type::String)]),
    ], &mut lowering)
}

#[test]
fn advance_uses_iteration_cursor_and_keeps_preceding_cleanup_in_place() {
    let mut block = advance_block();
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(matches!(block.statements.as_slice(), [Statement::Declare(5, _)]));
    assert_eq!(plan.effects, vec![
        (0, MirStmt::ResetTokens { cursor: 1, iteration: 2 }),
        (1, MirStmt::Releases(vec![(4, Type::String)])),
        (1, MirStmt::AdvanceTokens { cursor: 2, element: 5, advanced: 6 }),
    ]);
    assert_eq!(plan.deferred, vec![(7, Type::String)]);
}

#[test]
fn malformed_advance_operands_leave_fallback_intact() {
    for (index, replacement) in [(0, Some((1, Type::Tokens))), (1, Some((5, Type::Bool))), (2, None)] {
        let mut block = advance_block();
        let MirRvalue::Intrinsic("advance_tokens", args, _) = &mut block.bindings[3].rvalue else {
            panic!("expected advance intrinsic");
        };
        if let Some((id, ty)) = replacement {
            args[index] = MirOperand::Place(MirPlace::Local(id, ty));
        } else {
            args.remove(index);
        }
        assert!(BlockEmission::prepare(&mut block).is_err());
        assert_eq!(block.statements.len(), 5);
    }
}

fn print_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Print(Printed::Text(String::new())),
        Statement::Print(Printed::Expr(Expr::Variable(9, Type::String, 1, 1))),
        Statement::Frees(vec![(3, Type::String)]),
        Statement::Print(Printed::Text(r#"100%\"ok\"\n"#.into())),
    ], &mut lowering)
}

#[test]
fn literal_print_preserves_escapes_and_prevents_cleanup_deferral() {
    let mut block = print_block();
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(matches!(block.statements.as_slice(), [Statement::Print(Printed::Expr(_))]));
    assert!(plan.deferred.is_empty());
    assert_eq!(plan.effects, vec![
        (0, MirStmt::PrintText(Rc::from(""))),
        (1, MirStmt::Releases(vec![(3, Type::String)])),
        (1, MirStmt::PrintText(Rc::from(r#"100%\"ok\"\n"#))),
    ]);
    let MirStmt::PrintText(text) = &plan.effects[2].1 else { unreachable!() };
    let mut out = String::new();
    crate::frontend::codegen::emit_print_text(text, &mut out);
    assert_eq!(out, "    ae_print_cstr(\"100%\\\"ok\\\"\\n\");\n");
}

#[test]
fn malformed_literal_print_is_rejected_before_removing_statements() {
    for args in [
        vec![],
        vec![MirOperand::Int(0)],
        vec![MirOperand::Str(Rc::from("changed"), 0, 0)],
        vec![MirOperand::Str(Rc::from(""), 1, 0)],
        vec![MirOperand::Str(Rc::from(""), 0, 0), MirOperand::Int(0)],
    ] {
        let mut block = print_block();
        let MirRvalue::Intrinsic("print", operands, _) = &mut block.bindings[0].rvalue else {
            panic!("missing literal print");
        };
        *operands = args;
        assert!(BlockEmission::prepare(&mut block).is_err());
        assert_eq!(block.statements.len(), 4);
    }
    let mut block = print_block();
    block.bindings.pop();
    assert!(BlockEmission::prepare(&mut block).is_err());
}

fn scalar_print_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Print(Printed::Expr(Expr::Number(-42))),
        Statement::Print(Printed::Expr(Expr::Variable(9, Type::String, 1, 1))),
        Statement::Print(Printed::Expr(Expr::BoolLit(false))),
        Statement::Frees(vec![]),
        Statement::Print(Printed::Expr(Expr::CharLit('🙂'))),
    ], &mut lowering)
}

#[test]
fn scalar_prints_match_tree_c_across_fallback_and_cleanup() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = scalar_print_block();
    let mut tree = String::new();
    let mut next = 7;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(plan.effects, vec![
        (0, MirStmt::PrintInt(-42)),
        (1, MirStmt::PrintBool(false)),
        (1, MirStmt::Releases(vec![])),
        (1, MirStmt::PrintChar('🙂')),
    ]);
    assert!(matches!(block.statements.as_slice(), [Statement::Print(Printed::Expr(Expr::Variable(..)))]));
    let mut out = String::new();
    let mut mir_next = 7;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn malformed_scalar_prints_leave_all_statements_intact() {
    for (index, args) in [
        (0, vec![MirOperand::Int(42)]),
        (2, vec![MirOperand::Int(0)]),
        (2, vec![MirOperand::Bool(true)]),
        (4, vec![]),
        (4, vec![MirOperand::Char('x')]),
        (4, vec![MirOperand::Char('🙂'), MirOperand::Char('x')]),
    ] {
        let mut block = scalar_print_block();
        let MirRvalue::Intrinsic("print_scalar", operands, _) = &mut block.bindings[index].rvalue else {
            panic!("missing scalar print");
        };
        *operands = args;
        assert!(BlockEmission::prepare(&mut block).is_err());
        assert_eq!(block.statements.len(), 5);
    }
    let mut block = scalar_print_block();
    block.bindings[4].target = MirPlace::Temp(4, Type::Bool);
    assert!(BlockEmission::prepare(&mut block).is_err());
    block.bindings.pop();
    assert!(BlockEmission::prepare(&mut block).is_err());
}

fn scalar_binding_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Number(7)),
        Statement::Declare(2, Expr::BoolLit(true)),
        Statement::Declare(3, Expr::CharLit('x')),
        Statement::Declare(4, Expr::FloatLit(1.5)),
        Statement::Declare(5, Expr::Variable(1, Type::Int(IntTy::I64), 1, 1)),
        Statement::Assign(5, Expr::Number(9), false),
        Statement::Frees(vec![]),
        Statement::Declare(6, Expr::Variable(2, Type::Bool, 2, 1)),
    ], &mut lowering)
}

#[test]
fn scalar_bindings_emit_from_validated_mir_and_match_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = scalar_binding_block();
    let mut tree = String::new();
    let mut next = 3;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    assert_eq!(plan.effects, vec![
        (0, MirStmt::Declare { id: 1, ty: Type::Int(IntTy::I64), value: MirValue::Int(7) }),
        (0, MirStmt::Declare { id: 2, ty: Type::Bool, value: MirValue::Bool(true) }),
        (0, MirStmt::Declare { id: 3, ty: Type::Char, value: MirValue::Char('x') }),
        (0, MirStmt::Declare { id: 4, ty: Type::Float(FloatTy::F64), value: MirValue::Float(1.5) }),
        (0, MirStmt::Declare { id: 5, ty: Type::Int(IntTy::I64), value: MirValue::Local(1, Type::Int(IntTy::I64)) }),
        (0, MirStmt::Assign { id: 5, value: MirValue::Int(9) }),
        (0, MirStmt::Releases(vec![])),
        (0, MirStmt::Declare { id: 6, ty: Type::Bool, value: MirValue::Local(2, Type::Bool) }),
    ]);
    let mut out = String::new();
    let mut mir_next = 3;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn non_scalar_declare_and_release_assign_stay_on_the_fallback() {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Call(
            9,
            vec![Argument::Value(Expr::StrLit("s".into(), 1, 1))],
            Type::Int(IntTy::I64),
        )),
        Statement::Declare(2, Expr::Variable(1, Type::String, 1, 1)),
        Statement::Assign(2, Expr::Variable(1, Type::String, 1, 1), true),
    ], &mut lowering);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    // The string-variable moves and the string-argument call stay on the tree
    // emitter; nothing here converts to a scalar effect.
    assert!(plan.effects.is_empty());
    assert_eq!(block.statements.len(), 3);
}

#[test]
fn mismatched_scalar_binding_target_is_rejected_before_removal() {
    let mut block = scalar_binding_block();
    block.bindings[0].target = MirPlace::Local(9, Type::Int(IntTy::I64));
    assert!(BlockEmission::prepare(&mut block).is_err());
    assert_eq!(block.statements.len(), 8);
    let mut block = scalar_binding_block();
    block.bindings[0].rvalue = MirRvalue::Use(MirOperand::Bool(true));
    assert!(BlockEmission::prepare(&mut block).is_err());
    assert_eq!(block.statements.len(), 8);
    let mut block = scalar_binding_block();
    block.bindings.pop();
    assert!(BlockEmission::prepare(&mut block).is_err());
    assert_eq!(block.statements.len(), 8);
}

fn string_literal_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::StrLit("a\\nb".into(), 2, 13)),
        Statement::Declare(2, Expr::StrLit("x".into(), 3, 9)),
        Statement::Assign(2, Expr::StrLit("y".into(), 4, 9), true),
        Statement::Frees(vec![]),
        Statement::Assign(1, Expr::StrLit("z".into(), 5, 9), false),
    ], &mut lowering)
}

#[test]
fn string_literal_declare_and_assign_emit_from_validated_mir() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = string_literal_block();
    let mut tree = String::new();
    let mut next = 4;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    assert_eq!(plan.effects, vec![
        (0, MirStmt::DeclareStr { id: 1, text: Rc::from("a\\nb"), line: 2, col: 13 }),
        (0, MirStmt::DeclareStr { id: 2, text: Rc::from("x"), line: 3, col: 9 }),
        (0, MirStmt::AssignStr { id: 2, text: Rc::from("y"), line: 4, col: 9, release_old: true }),
        (0, MirStmt::Releases(vec![])),
        (0, MirStmt::AssignStr { id: 1, text: Rc::from("z"), line: 5, col: 9, release_old: false }),
    ]);
    let mut out = String::new();
    let mut mir_next = 4;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn malformed_string_literal_binding_is_rejected_before_removal() {
    for mutate in 0..4 {
        let mut block = string_literal_block();
        match mutate {
            0 => {
                let MirRvalue::Use(MirOperand::Str(text, _, _)) = &mut block.bindings[0].rvalue else { panic!() };
                *text = Rc::from("changed");
            }
            1 => {
                let MirRvalue::Use(MirOperand::Str(_, line, _)) = &mut block.bindings[0].rvalue else { panic!() };
                *line = 9;
            }
            2 => block.bindings[0].target = MirPlace::Local(9, Type::String),
            _ => block.bindings[0].target = MirPlace::Local(1, Type::StrView),
        }
        assert!(BlockEmission::prepare(&mut block).is_err());
        assert_eq!(block.statements.len(), 5);
    }
    let mut block = string_literal_block();
    block.bindings.remove(1);
    assert!(BlockEmission::prepare(&mut block).is_err());
    assert_eq!(block.statements.len(), 5);
}

fn assert_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Assert(Expr::BoolLit(true), 3, 5),
        Statement::Assert(Expr::Variable(1, Type::Bool, 2, 9), 4, 7),
        Statement::Frees(vec![]),
        Statement::Assert(Expr::BoolLit(false), 8, 9),
    ], &mut lowering)
}

#[test]
fn bool_asserts_emit_from_validated_mir_and_match_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = assert_block();
    let mut tree = String::new();
    let mut next = 2;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    assert_eq!(plan.effects, vec![
        (0, MirStmt::Assert { value: AssertCond::Bool(true), line: 3, col: 5 }),
        (0, MirStmt::Assert { value: AssertCond::Local(1), line: 4, col: 7 }),
        (0, MirStmt::Releases(vec![])),
        (0, MirStmt::Assert { value: AssertCond::Bool(false), line: 8, col: 9 }),
    ]);
    let mut out = String::new();
    let mut mir_next = 2;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn computed_assert_condition_emits_as_a_value_chain() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Assert(Expr::Binary(
            Box::new(Expr::Number(1)),
            Kind::Greater,
            Box::new(Expr::Number(0)),
            5, 9, Type::Bool,
        ), 6, 5),
        Statement::Assert(Expr::BoolLit(true), 7, 5),
    ], &mut lowering);
    let mut tree = String::new();
    let mut next = 3;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    assert_eq!(plan.effects, vec![
        (0, MirStmt::Seq(vec![
            MirStmt::Step {
                temp: 0,
                ty: Type::Bool,
                expr: TempExpr::Binary {
                    ty: Type::Bool,
                    lhs: MirValue::Int(1),
                    op: Kind::Greater,
                    rhs: MirValue::Int(0),
                    line: 5,
                    col: 9,
                },
            },
            MirStmt::Assert { value: AssertCond::Temp(0), line: 6, col: 5 },
        ])),
        (0, MirStmt::Assert { value: AssertCond::Bool(true), line: 7, col: 5 }),
    ]);
    let mut out = String::new();
    let mut mir_next = 3;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn missing_assert_binding_is_rejected() {
    let mut block = assert_block();
    block.bindings.remove(1);
    assert!(BlockEmission::prepare(&mut block).is_err());
    assert_eq!(block.statements.len(), 4);
}

fn vec_push_pop_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::GVecPush(1, Expr::Number(7), Type::Int(IntTy::I64), 4, 5),
        Statement::GVecPush(1, Expr::Variable(3, Type::Int(IntTy::I64), 5, 9), Type::Int(IntTy::I64), 5, 5),
        Statement::GVecPush(1, Expr::Call(9, vec![], Type::Int(IntTy::I64)), Type::Int(IntTy::I64), 6, 5),
        Statement::GVecPop(1, Type::Int(IntTy::I64), 7, 5),
        Statement::StrVecPush(2, Expr::StrLit("a".into(), 8, 9), 8, 5, false),
        Statement::StrVecPop(2, 9, 5),
    ], &mut lowering)
}

#[test]
fn scalar_vector_push_and_pop_emit_from_validated_mir() {
    let mut block = vec_push_pop_block();
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(plan.effects, vec![
        (0, MirStmt::PushScalar {
            id: 1, elem_ty: Type::Int(IntTy::I64),
            value: MirValue::Int(7), line: 4, col: 5,
        }),
        (0, MirStmt::PushScalar {
            id: 1, elem_ty: Type::Int(IntTy::I64),
            value: MirValue::Local(3, Type::Int(IntTy::I64)), line: 5, col: 5,
        }),
        (1, MirStmt::VecPop { id: 1, elem_ty: Type::Int(IntTy::I64), line: 7, col: 5 }),
        (1, MirStmt::PushStr {
            id: 2, text: Rc::from("a"), text_line: 8, text_col: 9, line: 8, col: 5,
        }),
        (1, MirStmt::VecPop { id: 2, elem_ty: Type::String, line: 9, col: 5 }),
    ]);
    assert_eq!(block.statements.len(), 1);
    assert!(matches!(block.statements[0], Statement::GVecPush(1, Expr::Call(..), _, 6, 5)));
}

#[test]
fn scalar_vector_push_matches_tree_c_and_temp_numbering() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::GVecPush(1, Expr::Number(7), Type::Int(IntTy::I64), 4, 5),
        Statement::GVecPop(1, Type::Int(IntTy::I64), 5, 5),
        Statement::StrVecPop(2, 6, 5),
    ], &mut lowering);
    let mut tree = String::new();
    let mut next = 5;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 5;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn mismatched_vector_push_slot_is_rejected() {
    let mut block = vec_push_pop_block();
    let MirRvalue::Intrinsic("push", args, _) = &mut block.bindings[0].rvalue else { panic!() };
    args[0] = MirOperand::Place(MirPlace::Local(9, Type::Vector(0)));
    assert!(BlockEmission::prepare(&mut block).is_err());
    assert_eq!(block.statements.len(), 6);
}

fn print_value_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Print(Printed::Expr(Expr::Variable(1, Type::Int(IntTy::I64), 3, 11))),
        Statement::Print(Printed::Expr(Expr::Variable(2, Type::Bool, 4, 11))),
        Statement::Print(Printed::Expr(Expr::Variable(3, Type::Char, 5, 11))),
        Statement::Print(Printed::Expr(Expr::Binary(
            Box::new(Expr::Number(1)),
            Kind::Plus,
            Box::new(Expr::Number(2)),
            6, 13, Type::Int(IntTy::I64),
        ))),
        Statement::Print(Printed::Expr(Expr::Number(4))),
    ], &mut lowering)
}

#[test]
fn non_literal_scalar_prints_emit_from_validated_mir() {
    let mut block = print_value_block();
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(plan.effects, vec![
        (0, MirStmt::PrintScalar { ty: Type::Int(IntTy::I64), value: MirValue::Local(1, Type::Int(IntTy::I64)) }),
        (0, MirStmt::PrintScalar { ty: Type::Bool, value: MirValue::Local(2, Type::Bool) }),
        (0, MirStmt::PrintScalar { ty: Type::Char, value: MirValue::Local(3, Type::Char) }),
        (0, MirStmt::Seq(vec![
            MirStmt::Step {
                temp: 3,
                ty: Type::Int(IntTy::I64),
                expr: TempExpr::Binary {
                    ty: Type::Int(IntTy::I64),
                    lhs: MirValue::Int(1),
                    op: Kind::Plus,
                    rhs: MirValue::Int(2),
                    line: 6,
                    col: 13,
                },
            },
            MirStmt::PrintScalar {
                ty: Type::Int(IntTy::I64),
                value: MirValue::Temp(3, Type::Int(IntTy::I64)),
            },
        ])),
        (0, MirStmt::PrintInt(4)),
    ]);
    assert!(block.statements.is_empty());
}

#[test]
fn scalar_print_value_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Print(Printed::Expr(Expr::Variable(1, Type::Int(IntTy::I64), 3, 11))),
        Statement::Print(Printed::Expr(Expr::Variable(2, Type::Float(FloatTy::F64), 4, 11))),
        Statement::Print(Printed::Expr(Expr::Variable(6, Type::Float(FloatTy::F32), 4, 11))),
        Statement::Print(Printed::Expr(Expr::Variable(7, Type::Int(IntTy::Usize), 4, 11))),
        Statement::Print(Printed::Expr(Expr::FloatLit(1.5))),
        Statement::Print(Printed::Expr(Expr::BoolLit(true))),
        Statement::Print(Printed::Expr(Expr::Number(4))),
    ], &mut lowering);
    let mut tree = String::new();
    let mut next = 3;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 3;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn string_print_consumes_its_effect_and_keeps_the_tree_statement() {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Print(Printed::Expr(Expr::Variable(1, Type::String, 3, 11))),
        Statement::Print(Printed::Expr(Expr::Number(7))),
    ], &mut lowering);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(block.statements.len(), 1);
    assert!(matches!(block.statements[0], Statement::Print(Printed::Expr(Expr::Variable(1, Type::String, ..)))));
    assert_eq!(plan.effects, vec![(1, MirStmt::PrintInt(7))]);
}

fn bind_payload_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::BindPayload(1, 0, vec![(0, 0)], Type::Int(IntTy::I64)),
        Statement::BindPayload(2, 0, vec![(1, 0), (0, 1)], Type::String),
        Statement::BindPayload(3, 0, vec![(1, 1)], Type::Bool),
    ], &mut lowering)
}

#[test]
fn bind_payload_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = bind_payload_block();
    let mut tree = String::new();
    let mut next = 3;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    assert_eq!(plan.effects, vec![
        (0, MirStmt::BindPayload { id: 1, subject: 0, path: vec![(0, 0)], ty: Type::Int(IntTy::I64) }),
        (0, MirStmt::BindPayload { id: 2, subject: 0, path: vec![(1, 0), (0, 1)], ty: Type::String }),
        (0, MirStmt::BindPayload { id: 3, subject: 0, path: vec![(1, 1)], ty: Type::Bool }),
    ]);
    let mut out = String::new();
    let mut mir_next = 3;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn mismatched_bind_payload_subject_is_rejected() {
    let mut block = bind_payload_block();
    let MirRvalue::Intrinsic("bind_payload", args, _) = &mut block.bindings[0].rvalue else { panic!() };
    args[1] = MirOperand::Int(9);
    assert!(BlockEmission::prepare(&mut block).is_err());
    assert_eq!(block.statements.len(), 3);
    let mut block = bind_payload_block();
    let MirRvalue::Intrinsic("bind_payload", args, _) = &mut block.bindings[0].rvalue else { panic!() };
    args.pop();
    assert!(BlockEmission::prepare(&mut block).is_err());
    assert_eq!(block.statements.len(), 3);
}

#[test]
fn string_literal_vector_push_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::StrVecPush(1, Expr::StrLit("a".into(), 8, 9), 8, 5, false),
        Statement::StrVecPush(1, Expr::StrLit("b".into(), 9, 9), 9, 5, true),
        Statement::StrVecPush(1, Expr::Variable(3, Type::String, 10, 9), 10, 5, false),
    ], &mut lowering);
    let mut tree = String::new();
    let mut next = 4;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(plan.effects, vec![
        (0, MirStmt::PushStr {
            id: 1, text: Rc::from("a"), text_line: 8, text_col: 9, line: 8, col: 5,
        }),
    ]);
    assert_eq!(block.statements.len(), 2);
    let mut out = String::new();
    let mut mir_next = 4;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

fn field_store_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::FieldStore(
            1,
            vec![("x".to_string(), Type::Int(IntTy::I64))],
            Type::Int(IntTy::I64),
            Expr::Number(5),
            Type::Struct(0),
            None,
        ),
        Statement::FieldStore(
            1,
            vec![("name".to_string(), Type::String)],
            Type::String,
            Expr::StrLit("b".into(), 7, 14),
            Type::Struct(0),
            None,
        ),
    ], &mut lowering)
}

#[test]
fn scalar_field_store_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = field_store_block();
    let mut tree = String::new();
    let mut next = 6;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(plan.effects, vec![
        (0, MirStmt::FieldStoreScalar {
            id: 1,
            path: vec![("x".to_string(), Type::Int(IntTy::I64))],
            base_ty: Type::Struct(0),
            fty: Type::Int(IntTy::I64),
            value: MirValue::Int(5),
        }),
    ]);
    assert_eq!(block.statements.len(), 1);
    let mut out = String::new();
    let mut mir_next = 6;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn mismatched_field_store_path_is_rejected() {
    let mut block = field_store_block();
    block.bindings[0].target = MirPlace::Field(
        Box::new(MirPlace::Local(1, Type::Struct(0))),
        "other".to_string(),
        Type::Int(IntTy::I64),
    );
    assert!(BlockEmission::prepare(&mut block).is_err());
    assert_eq!(block.statements.len(), 2);
}

fn field_read_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Field(
            Box::new(Expr::Variable(0, Type::Struct(0), 1, 1)),
            "x".to_string(),
            Type::Int(IntTy::I64),
        )),
        Statement::Assign(2, Expr::Field(
            Box::new(Expr::Variable(0, Type::StructRef(0), 2, 1)),
            "y".to_string(),
            Type::Int(IntTy::I64),
        ), false),
    ], &mut lowering)
}

#[test]
fn scalar_field_read_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = field_read_block();
    let mut tree = String::new();
    let mut next = 5;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(plan.effects, vec![
        (0, MirStmt::FieldRead {
            id: 1,
            declare: true,
            ty: Type::Int(IntTy::I64),
            root: 0,
            base_ty: Type::Struct(0),
            path: vec![("x".to_string(), Type::Int(IntTy::I64))],
        }),
        (0, MirStmt::FieldRead {
            id: 2,
            declare: false,
            ty: Type::Int(IntTy::I64),
            root: 0,
            base_ty: Type::StructRef(0),
            path: vec![("y".to_string(), Type::Int(IntTy::I64))],
        }),
    ]);
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 5;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn mismatched_field_read_type_is_rejected() {
    let mut block = field_read_block();
    block.bindings[0].target = MirPlace::Local(1, Type::Bool);
    assert!(BlockEmission::prepare(&mut block).is_err());
    assert_eq!(block.statements.len(), 2);
}

fn binary_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Binary(
            Box::new(Expr::Variable(0, Type::Int(IntTy::I64), 2, 13)),
            Kind::Plus,
            Box::new(Expr::Number(3)),
            2, 15, Type::Int(IntTy::I64),
        )),
        Statement::Assign(2, Expr::Binary(
            Box::new(Expr::Variable(0, Type::Int(IntTy::I64), 3, 9)),
            Kind::Greater,
            Box::new(Expr::Variable(1, Type::Int(IntTy::I64), 3, 13)),
            3, 11, Type::Bool,
        ), false),
        Statement::Declare(3, Expr::Binary(
            Box::new(Expr::Call(9, vec![], Type::Int(IntTy::I64))),
            Kind::Plus,
            Box::new(Expr::Number(1)),
            4, 15, Type::Int(IntTy::I64),
        )),
    ], &mut lowering)
}

#[test]
fn scalar_binary_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = binary_block();
    let mut tree = String::new();
    let mut next = 7;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(plan.effects, vec![
        (0, MirStmt::Binary {
            id: 1,
            declare: true,
            ty: Type::Int(IntTy::I64),
            lhs: MirValue::Local(0, Type::Int(IntTy::I64)),
            op: Kind::Plus,
            rhs: MirValue::Int(3),
            line: 2,
            col: 15,
        }),
        (0, MirStmt::Binary {
            id: 2,
            declare: false,
            ty: Type::Bool,
            lhs: MirValue::Local(0, Type::Int(IntTy::I64)),
            op: Kind::Greater,
            rhs: MirValue::Local(1, Type::Int(IntTy::I64)),
            line: 3,
            col: 11,
        }),
        (0, MirStmt::Seq(vec![
            MirStmt::Step {
                temp: 0,
                ty: Type::Int(IntTy::I64),
                expr: TempExpr::Call {
                    ty: Type::Int(IntTy::I64),
                    callee: CallCallee::Function(9),
                    args: vec![],
                },
            },
            MirStmt::Binary {
                id: 3,
                declare: true,
                ty: Type::Int(IntTy::I64),
                lhs: MirValue::Temp(0, Type::Int(IntTy::I64)),
                op: Kind::Plus,
                rhs: MirValue::Int(1),
                line: 4,
                col: 15,
            },
        ])),
    ]);
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 7;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn mismatched_binary_result_type_is_rejected() {
    let mut block = binary_block();
    block.bindings[0].target = MirPlace::Local(1, Type::Bool);
    assert!(BlockEmission::prepare(&mut block).is_err());
    assert_eq!(block.statements.len(), 3);
}

fn call_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Call(
            0,
            vec![
                Argument::Value(Expr::Number(2)),
                Argument::Value(Expr::Variable(2, Type::Int(IntTy::I64), 2, 9)),
            ],
            Type::Int(IntTy::I64),
        )),
        Statement::Assign(3, Expr::FnCall(
            4,
            vec![Argument::Value(Expr::Number(1))],
            Type::Int(IntTy::I64),
            3,
        ), false),
        Statement::Declare(5, Expr::Call(
            0,
            vec![Argument::Value(Expr::StrLit("a".into(), 4, 9))],
            Type::Int(IntTy::I64),
        )),
    ], &mut lowering)
}

#[test]
fn scalar_call_with_simple_args_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = call_block();
    let mut tree = String::new();
    let mut next = 6;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(plan.effects, vec![
        (0, MirStmt::Call {
            id: 1,
            declare: true,
            ty: Type::Int(IntTy::I64),
            callee: CallCallee::Function(0),
            args: vec![MirValue::Int(2), MirValue::Local(2, Type::Int(IntTy::I64))],
        }),
        (0, MirStmt::Call {
            id: 3,
            declare: false,
            ty: Type::Int(IntTy::I64),
            callee: CallCallee::Closure(4),
            args: vec![MirValue::Int(1)],
        }),
    ]);
    assert_eq!(block.statements.len(), 1);
    assert!(matches!(block.statements[0], Statement::Declare(5, Expr::Call(..))));
    let mut out = String::new();
    let mut mir_next = 6;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn call_with_string_argument_stays_on_the_fallback() {
    let mut block = call_block();
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(plan.effects.len(), 2);
    assert_eq!(block.statements.len(), 1);
}

fn slice_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Slice(
            Box::new(Expr::Variable(0, Type::String, 3, 19)),
            Box::new(Expr::Number(0)),
            Box::new(Expr::Number(2)),
            3, 13,
        )),
        Statement::Assign(1, Expr::Slice(
            Box::new(Expr::Variable(0, Type::String, 5, 15)),
            Box::new(Expr::Variable(2, Type::Int(IntTy::I64), 5, 21)),
            Box::new(Expr::Number(4)),
            5, 9,
        ), true),
        Statement::Declare(3, Expr::Slice(
            Box::new(Expr::Variable(0, Type::String, 6, 15)),
            Box::new(Expr::Call(9, vec![], Type::Int(IntTy::I64))),
            Box::new(Expr::Number(4)),
            6, 9,
        )),
    ], &mut lowering)
}

#[test]
fn string_slice_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = slice_block();
    let mut tree = String::new();
    let mut next = 9;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(plan.effects, vec![
        (0, MirStmt::StringSlice {
            id: 1, declare: true, release_old: false, src: 0, probe_line: 3, probe_col: 19,
            start: MirValue::Int(0), end: MirValue::Int(2), line: 3, col: 13,
        }),
        (0, MirStmt::StringSlice {
            id: 1, declare: false, release_old: true, src: 0, probe_line: 5, probe_col: 15,
            start: MirValue::Local(2, Type::Int(IntTy::I64)), end: MirValue::Int(4), line: 5, col: 9,
        }),
    ]);
    assert_eq!(block.statements.len(), 1);
    assert!(matches!(block.statements[0], Statement::Declare(3, Expr::Slice(..))));
    let mut out = String::new();
    let mut mir_next = 9;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

fn negate_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Neg(
            Box::new(Expr::Variable(0, Type::Int(IntTy::I64), 2, 13)),
            2, 13,
        )),
        Statement::Declare(2, Expr::Neg(
            Box::new(Expr::Variable(3, Type::Float(FloatTy::F64), 3, 13)),
            3, 13,
        )),
        Statement::Assign(1, Expr::Neg(
            Box::new(Expr::Variable(0, Type::Int(IntTy::I64), 4, 9)),
            4, 9,
        ), false),
    ], &mut lowering)
}

#[test]
fn scalar_negation_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = negate_block();
    let mut tree = String::new();
    let mut next = 4;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(plan.effects, vec![
        (0, MirStmt::Negate {
            id: 1, declare: true, ty: Type::Int(IntTy::I64),
            value: MirValue::Local(0, Type::Int(IntTy::I64)), line: 2, col: 13,
        }),
        (0, MirStmt::Negate {
            id: 2, declare: true, ty: Type::Float(FloatTy::F64),
            value: MirValue::Local(3, Type::Float(FloatTy::F64)), line: 3, col: 13,
        }),
        (0, MirStmt::Negate {
            id: 1, declare: false, ty: Type::Int(IntTy::I64),
            value: MirValue::Local(0, Type::Int(IntTy::I64)), line: 4, col: 9,
        }),
    ]);
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 4;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

fn len_block() -> MirBlock {
    let ctx = CompileContext::new();
    let elem = ctx.find_vector_elem(Type::Int(IntTy::I64)).unwrap_or(0);
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Len(
            Box::new(Expr::Variable(0, Type::String, 4, 13)),
            4, 13,
        )),
        Statement::Declare(2, Expr::Len(
            Box::new(Expr::Variable(3, Type::Vector(elem), 5, 13)),
            5, 13,
        )),
    ], &mut lowering)
}

#[test]
fn container_len_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = len_block();
    let mut tree = String::new();
    let mut next = 4;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    let elem = ctx.find_vector_elem(Type::Int(IntTy::I64)).unwrap_or(0);
    assert_eq!(plan.effects, vec![
        (0, MirStmt::Length {
            id: 1, declare: true, src: 0, base_ty: Type::String,
            probe_line: 4, probe_col: 13, line: 4, col: 13,
        }),
        (0, MirStmt::Length {
            id: 2, declare: true, src: 3, base_ty: Type::Vector(elem),
            probe_line: 5, probe_col: 13, line: 5, col: 13,
        }),
    ]);
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 4;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

fn bytes_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Bytes(
            Box::new(Expr::Variable(0, Type::String, 3, 19)),
            3, 21,
        )),
        Statement::Assign(1, Expr::Bytes(
            Box::new(Expr::Variable(0, Type::String, 4, 15)),
            4, 17,
        ), true),
    ], &mut lowering)
}

#[test]
fn bytes_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = bytes_block();
    let mut tree = String::new();
    let mut next = 4;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    let elem = ctx.find_vector_elem(Type::Int(IntTy::I64)).unwrap_or(0);
    assert_eq!(plan.effects, vec![
        (0, MirStmt::Bytes {
            id: 1, declare: true, release_old: false, src: 0, elem,
            probe_line: 3, probe_col: 19, line: 3, col: 21,
        }),
        (0, MirStmt::Bytes {
            id: 1, declare: false, release_old: true, src: 0, elem,
            probe_line: 4, probe_col: 15, line: 4, col: 17,
        }),
    ]);
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 4;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

fn chain_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Binary(
            Box::new(Expr::Call(9, vec![Argument::Value(Expr::Variable(0, Type::Int(IntTy::I64), 2, 13))], Type::Int(IntTy::I64))),
            Kind::Plus,
            Box::new(Expr::Number(1)),
            2, 21, Type::Int(IntTy::I64),
        )),
        Statement::Print(Printed::Expr(Expr::Binary(
            Box::new(Expr::Variable(0, Type::Int(IntTy::I64), 3, 15)),
            Kind::Star,
            Box::new(Expr::Number(2)),
            3, 13, Type::Int(IntTy::I64),
        ))),
        Statement::Print(Printed::Expr(Expr::Call(
            9,
            vec![Argument::Value(Expr::Number(4))],
            Type::Int(IntTy::I64),
        ))),
    ], &mut lowering)
}

#[test]
fn value_chains_emit_from_validated_mir_and_match_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = chain_block();
    let mut tree = String::new();
    let mut next = 6;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert_eq!(plan.effects, vec![
        (0, MirStmt::Seq(vec![
            MirStmt::Step {
                temp: 0,
                ty: Type::Int(IntTy::I64),
                expr: TempExpr::Call {
                    ty: Type::Int(IntTy::I64),
                    callee: CallCallee::Function(9),
                    args: vec![MirValue::Local(0, Type::Int(IntTy::I64))],
                },
            },
            MirStmt::Binary {
                id: 1,
                declare: true,
                ty: Type::Int(IntTy::I64),
                lhs: MirValue::Temp(0, Type::Int(IntTy::I64)),
                op: Kind::Plus,
                rhs: MirValue::Int(1),
                line: 2,
                col: 21,
            },
        ])),
        (0, MirStmt::Seq(vec![
            MirStmt::Step {
                temp: 1,
                ty: Type::Int(IntTy::I64),
                expr: TempExpr::Binary {
                    ty: Type::Int(IntTy::I64),
                    lhs: MirValue::Local(0, Type::Int(IntTy::I64)),
                    op: Kind::Star,
                    rhs: MirValue::Int(2),
                    line: 3,
                    col: 13,
                },
            },
            MirStmt::PrintScalar {
                ty: Type::Int(IntTy::I64),
                value: MirValue::Temp(1, Type::Int(IntTy::I64)),
            },
        ])),
        (0, MirStmt::Seq(vec![
            MirStmt::Step {
                temp: 3,
                ty: Type::Int(IntTy::I64),
                expr: TempExpr::Call {
                    ty: Type::Int(IntTy::I64),
                    callee: CallCallee::Function(9),
                    args: vec![MirValue::Int(4)],
                },
            },
            MirStmt::PrintScalar {
                ty: Type::Int(IntTy::I64),
                value: MirValue::Temp(3, Type::Int(IntTy::I64)),
            },
        ])),
    ]);
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 6;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

fn len_chain_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Binary(
            Box::new(Expr::Len(
                Box::new(Expr::Variable(0, Type::String, 3, 19)),
                3, 13,
            )),
            Kind::Plus,
            Box::new(Expr::Number(1)),
            3, 21, Type::Int(IntTy::I64),
        )),
    ], &mut lowering)
}

#[test]
fn length_in_a_value_chain_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = len_chain_block();
    let mut tree = String::new();
    let mut next = 5;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(matches!(
        plan.effects.as_slice(),
        [(0, MirStmt::Seq(steps))] if steps.len() == 3
    ));
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 5;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}
