use super::*;
use crate::frontend::mir::FieldValue;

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
            id: 1, declare: true, release_old: false, src: 0, elem, base_view: false,
            probe_line: 3, probe_col: 19, line: 3, col: 21,
        }),
        (0, MirStmt::Bytes {
            id: 1, declare: false, release_old: true, src: 0, elem, base_view: false,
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
                    args: vec![CallArg::Value(MirValue::Local(0, Type::Int(IntTy::I64)))],
                view_releases: vec![]},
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
                    args: vec![CallArg::Value(MirValue::Int(4))],
                view_releases: vec![]},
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


fn aggregate_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::StructLit(2, vec![
            Expr::Number(3),
            Expr::StrLit("abc".into(), 4, 29),
        ])),
        Statement::Declare(5, Expr::EnumLit("E", 9, 0, vec![Expr::Number(7)])),
        Statement::Declare(6, Expr::EnumLit("E", 9, 1, vec![])),
        Statement::Assign(6, Expr::EnumLit("E", 9, 0, vec![Expr::Number(8)]), false),
    ], &mut lowering)
}

#[test]
fn struct_and_enum_literals_emit_from_validated_mir() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = aggregate_block();
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    assert_eq!(plan.effects.len(), 4);
    let mut out = String::new();
    let mut mir_next = 8;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    let expected = "    ae_string t8 = ae_str_from(\"abc\", 4, 29);\n    ae_t2 t9 = { INT64_C(3), t8 };\n    AE_T2_ACTIVATE(t9);\n    ae_t2 v1 = t9;\n    ae_e9 t10 = { AE_E9_0, { .v0 = { INT64_C(7) } } };\n    ae_e9 v5 = t10;\n    ae_e9 t11 = { AE_E9_1, { 0 } };\n    ae_e9 v6 = t11;\n    ae_e9 t12 = { AE_E9_0, { .v0 = { INT64_C(8) } } };\n    v6 = t12;\n";
    assert_eq!(out, expected);
}

fn field_store_string_and_chain_block() -> MirBlock {
    let ctx = CompileContext::new();
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::FieldStore(
            1,
            vec![("name".to_string(), Type::String)],
            Type::String,
            Expr::StrLit("b".into(), 5, 14),
            Type::Struct(0),
            None,
        ),
        Statement::FieldStore(
            1,
            vec![("x".to_string(), Type::Int(IntTy::I64))],
            Type::Int(IntTy::I64),
            Expr::Binary(
                Box::new(Expr::Call(9, vec![Argument::Value(Expr::Number(3))], Type::Int(IntTy::I64))),
                Kind::Plus,
                Box::new(Expr::Number(1)),
                7, 16, Type::Int(IntTy::I64),
            ),
            Type::Struct(0),
            None,
        ),
    ], &mut lowering)
}

#[test]
fn field_store_string_and_computed_scalar_emit_from_validated_mir_and_match_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = field_store_string_and_chain_block();
    let mut tree = String::new();
    let mut next = 4;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    assert_eq!(plan.effects.len(), 2);
    let mut out = String::new();
    let mut mir_next = 4;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

fn vec_lit_block(ctx: &CompileContext) -> MirBlock {
    let int_vec = ctx.find_vector_elem(Type::Int(IntTy::I64)).expect("interned i64 vector");
    let str_vec = ctx.find_vector_elem(Type::String).expect("interned string vector");
    let mut lowering = MirLowering { next_temp: 0, ctx };
    lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::VecLit(
            vec![Expr::Number(1), Expr::Number(2)],
            Type::Vector(int_vec),
            3, 13,
        )),
        Statement::Declare(2, Expr::VecLit(
            vec![Expr::StrLit("a".into(), 5, 9)],
            Type::Vector(str_vec),
            5, 7,
        )),
        Statement::Assign(1, Expr::VecLit(
            vec![Expr::Number(6)],
            Type::Vector(int_vec),
            6, 10,
        ), true),
    ], &mut lowering)
}

#[test]
fn vector_literals_emit_from_validated_mir_and_match_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let mut ctx = CompileContext::new();
    ctx.intern_vector_elem(Type::Int(IntTy::I64));
    ctx.intern_vector_elem(Type::String);
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut block = vec_lit_block(&ctx);
    let mut tree = String::new();
    let mut next = 7;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    assert_eq!(plan.effects.len(), 3);
    let mut out = String::new();
    let mut mir_next = 7;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}

#[test]
fn moved_string_call_argument_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::Call(
            0,
            vec![Argument::Value(Expr::Variable(0, Type::String, 4, 19))],
            Type::Int(IntTy::I64),
        )),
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
fn struct_literal_moving_an_owned_string_emits_from_validated_mir() {
    use crate::frontend::{codegen, codegen_mir};
    let ctx = CompileContext::new();
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::StructLit(2, vec![
            Expr::Variable(0, Type::String, 4, 23),
            Expr::Number(3),
        ])),
    ], &mut lowering);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    assert_eq!(plan.effects, vec![(0, MirStmt::StructLit {
        id: 1,
        declare: true,
        release_old: false,
        ty: Type::Struct(2),
        sid: 2,
        fields: vec![
            FieldValue::MovedString { id: 0, probe_line: 4, probe_col: 23 },
            FieldValue::Value(MirValue::Int(3)),
        ],
    })]);
    let mut out = String::new();
    let mut mir_next = 4;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    let expected = "    if (!v0.ptr) ae_fail(\"use of moved string\", 4, 23);\n    ae_string t4 = v0;\n    ae_t2 t5 = { t4, INT64_C(3) };\n    AE_T2_ACTIVATE(t5);\n    ae_str_forfeit(&v0);\n    ae_t2 v1 = t5;\n";
    assert_eq!((out, mir_next), (expected.to_owned(), 6));
}

#[test]
fn vector_element_read_emits_from_validated_mir_and_matches_tree_c() {
    use crate::frontend::{codegen, codegen_mir};
    let mut ctx = CompileContext::new();
    ctx.intern_vector_elem(Type::Int(IntTy::I64));
    let cg = codegen::CodegenCtx { ctx: &ctx, structs: &[], enums: &[] };
    let mut lowering = MirLowering { next_temp: 0, ctx: &ctx };
    let mut block = lower(CfgTerminator::Exit(Expr::Number(0)), vec![
        Statement::Declare(1, Expr::VecIndex(
            0,
            Box::new(Expr::Number(0)),
            3, 15,
            false,
            Type::Int(IntTy::I64),
        )),
        Statement::Declare(2, Expr::VecIndex(
            0,
            Box::new(Expr::Variable(3, Type::Int(IntTy::I64), 6, 16)),
            6, 15,
            false,
            Type::Int(IntTy::I64),
        )),
    ], &mut lowering);
    let mut tree = String::new();
    let mut next = 4;
    codegen::emit_statements(&block.statements, &mut tree, &mut next, &cg);
    let plan = BlockEmission::prepare(&mut block).unwrap();
    assert!(block.statements.is_empty());
    assert_eq!(plan.effects.len(), 2);
    let mut out = String::new();
    let mut mir_next = 4;
    codegen_mir::emit_block_statements(&block, &plan, &mut out, &mut mir_next, &cg);
    assert_eq!((out, mir_next), (tree, next));
}
