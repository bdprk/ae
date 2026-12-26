use super::*;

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
        (1, MirStmt::PushStrMove {
            id: 1, src: 3, probe_line: 10, probe_col: 9, line: 10, col: 5,
        }),
    ]);
    assert_eq!(block.statements.len(), 1);
    let mut out = String::new();
    let mut mir_next = 4;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

fn call_arg_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Call(
            0,
            vec![Argument::View(Expr::Variable(0, Type::String, 3, 18))],
            Type::Int(IntTy::I64),
        )),
        Statement::Declare(2, Expr::Call(
            1,
            vec![
                Argument::FnPtr(3, 0),
                Argument::Value(Expr::Number(4)),
            ],
            Type::Int(IntTy::I64),
        )),
        Statement::Declare(3, Expr::Call(
            2,
            vec![Argument::Borrow(0, true)],
            Type::Int(IntTy::I64),
        )),
    ], &mut lowering)
}

#[test]
fn view_fnptr_and_borrow_call_arguments_emit_from_validated_mir_and_match_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = call_arg_block();
    let mut tree = String::new();
    let mut next = 4;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    assert_eq!(plan.effects.len(), 3);
    let mut out = String::new();
    let mut mir_next = 4;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn not_over_a_computed_bool_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Assert(Expr::Not(Box::new(Expr::Binary(
            Box::new(Expr::Variable(0, Type::Int(IntTy::I64), 2, 14)),
            Kind::Greater,
            Box::new(Expr::Number(5)),
            2, 16, Type::Bool,
        ))), 2, 5),
    ], &mut lowering);
    let mut tree = String::new();
    let mut next = 2;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 2;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn string_concatenations_emit_from_validated_mir_and_match_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Binary(
            Box::new(Expr::Variable(0, Type::String, 2, 14)),
            Kind::Plus,
            Box::new(Expr::StrLit("x".into(), 2, 18)),
            2, 16, Type::String,
        )),
        Statement::Declare(2, Expr::Binary(
            Box::new(Expr::Variable(3, Type::StrView, 3, 14)),
            Kind::Plus,
            Box::new(Expr::StrLit("z".into(), 3, 18)),
            3, 16, Type::String,
        )),
        Statement::Declare(4, Expr::Binary(
            Box::new(Expr::StrLit("w".into(), 4, 14)),
            Kind::Plus,
            Box::new(Expr::Variable(5, Type::String, 4, 20)),
            4, 18, Type::String,
        )),
    ], &mut lowering);
    let mut tree = String::new();
    let mut next = 5;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    assert_eq!(plan.effects.len(), 3);
    let mut out = String::new();
    let mut mir_next = 5;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn owned_string_concat_with_computed_rhs_snapshots_lhs_before_the_rhs() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Assign(0, Expr::Binary(
            Box::new(Expr::Variable(0, Type::String, 4, 5)),
            Kind::Plus,
            Box::new(Expr::Slice(
                Box::new(Expr::Variable(1, Type::String, 4, 12)),
                Box::new(Expr::Number(0)),
                Box::new(Expr::Number(1)),
                4, 12,
            )),
            4, 10, Type::String,
        ), true),
    ], &mut lowering);
    let mut tree = String::new();
    let mut next = 2;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 2;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn owned_string_concat_with_to_string_rhs_snapshots_lhs_before_the_rhs() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Assign(0, Expr::Binary(
            Box::new(Expr::Variable(0, Type::String, 4, 5)),
            Kind::Plus,
            Box::new(Expr::ToString(Box::new(Expr::Number(1)), 4, 12)),
            4, 10, Type::String,
        ), true),
    ], &mut lowering);
    let mut tree = String::new();
    let mut next = 2;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 2;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn literal_concat_with_to_string_uses_the_stack_digit_buffer() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(0, Expr::Binary(
            Box::new(Expr::StrLit(".ae-".into(), 3, 15)),
            Kind::Plus,
            Box::new(Expr::ToString(Box::new(Expr::Number(1)), 3, 22)),
            3, 20, Type::String,
        )),
    ], &mut lowering);
    let mut tree = String::new();
    let mut next = 1;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 1;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn owned_string_concat_with_strvec_index_rhs_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let mut ctx = CompileContext::new();
    ctx.intern_vector_elem(Type::String);
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Assign(0, Expr::Binary(
            Box::new(Expr::Variable(0, Type::String, 4, 5)),
            Kind::Plus,
            Box::new(Expr::StrVecIndex(1, Box::new(Expr::Number(0)), 4, 12, false)),
            4, 10, Type::String,
        ), true),
    ], &mut lowering);
    let mut tree = String::new();
    let mut next = 2;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    let mut out = String::new();
    let mut mir_next = 2;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}
