use crate::frontend::*;
use super::{expr_reads, statement_move_effects};

    #[test]
    fn indexed_access_reads_container_and_index() {
        let index = || Box::new(Expr::Variable(2, Type::Int(IntTy::I64), 0, 0));
        let expressions = [
            Expr::Index(1, 3, index(), 0, 0, Type::Int(IntTy::I64)),
            Expr::VecIndex(1, index(), 0, 0, false, Type::Int(IntTy::I64)),
            Expr::StrVecIndex(1, index(), 0, 0, false),
        ];
        for expr in expressions { assert_eq!(expr_reads(&expr), vec![1, 2]); }
    }

    #[test]
    fn compound_expressions_read_all_source_slots() {
        let var = |id| Box::new(Expr::Variable(id, Type::Int(IntTy::I64), 0, 0));
        let expressions = [
            (Expr::FnCall(1, vec![Argument::Value(*var(2))], Type::Int(IntTy::I64), 0), vec![1, 2]),
            (Expr::Tokens(1, None, var(2), 0, 0), vec![1, 2]),
            (Expr::SliceView(1, None, var(2), var(3), 0, 0), vec![1, 2, 3]),
            (Expr::Join(1, var(2), false, 0, 0), vec![1, 2]),
            (Expr::RunCommand(var(1), 2, Type::Int(IntTy::I64), 0, 0), vec![1, 2]),
        ];
        for (expr, expected) in expressions { assert_eq!(expr_reads(&expr), expected); }
    }

    #[test]
    fn map_expressions_read_map_slot_and_arguments() {
        let place = || MapPlace::Var(1, MapKind::Int);
        let key = || Box::new(Expr::Variable(2, Type::String, 0, 0));
        let delta = || Box::new(Expr::Variable(3, Type::Int(IntTy::I64), 0, 0));
        let expressions = [
            (Expr::MapGet(place(), key(), Type::Int(IntTy::I64), 0, 0), vec![1, 2]),
            (Expr::MapHas(place(), key(), 0, 0), vec![1, 2]),
            (Expr::MapRemove(place(), key(), 0, 0), vec![1, 2]),
            (Expr::MapInc(place(), key(), delta(), 0, 0), vec![1, 2, 3]),
            (Expr::MapKeys(place(), 0, 0), vec![1]),
        ];
        for (expr, expected) in expressions { assert_eq!(expr_reads(&expr), expected); }
    }

    #[test]
    fn owned_field_assignment_consumes_its_value() {
        let statement = Statement::FieldStore(1, vec![("value".to_owned(), Type::String)], Type::String, Expr::Variable(2, Type::String, 0, 0), Type::Struct(0), None);
        assert_eq!(statement_move_effects(&statement).moved, vec![2]);
    }

    #[test]
    fn forfeit_declaration_consumes_the_source_root() {
        // ADR-0250: `let v3 = v2.name;` moves the field; the field-specific
        // forfeit keeps v2 initialized for its remaining fields.
        let expr = Expr::Field(
            Box::new(Expr::Variable(2, Type::Struct(0), 0, 0)),
            "name".to_owned(),
            Type::String,
        );
        let effects = statement_move_effects(&Statement::DeclareFromField { dest: 3, value: expr, field_move: FieldMove { source: 2, path: vec![("f".to_owned(), Type::String)] } });
        assert!(effects.moved.is_empty());
        assert_eq!(effects.revived, vec![3]);
    }

    #[test]
    fn pointer_offset_walks_base_and_count_in_order() {
        let expr = Expr::PtrOffset(
            Box::new(Expr::Variable(1, Type::Int(IntTy::I64), 0, 0)),
            Box::new(Expr::Call(0, vec![Argument::Value(Expr::Variable(2, Type::String, 0, 0))], Type::Int(IntTy::I64), 0, 0)),
            false, 0, 0,
        );
        assert_eq!(expr_reads(&expr), vec![1, 2]);
        let effects = statement_move_effects(&Statement::Declare(3, expr));
        assert_eq!(effects.moved, vec![2]);
    }
