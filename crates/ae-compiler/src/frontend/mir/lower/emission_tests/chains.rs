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
        (0, MirStmt::FieldStoreStr {
            id: 1,
            path: vec![("name".to_string(), Type::String)],
            base_ty: Type::Struct(0),
            text: std::rc::Rc::from("b"),
            line: 7,
            col: 14,
        }),
    ]);
    assert!(block.statements.is_empty());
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
