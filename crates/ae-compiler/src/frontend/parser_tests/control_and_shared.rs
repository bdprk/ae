use crate::frontend::*;

pub(super) fn run(parser: &mut Parser<'_>, source: &str) {
        parser.sig.return_type = Type::Bool;
        let comparison = "local == 20";
        let start = source.find(comparison).unwrap();
        assert_eq!(
            parser.resolved_expressions().scalar_expression_types.get(&(start..start + comparison.len())),
            Some(&ae_hir::resolver::resolve::ExpressionType::Checked(ae_ty::Scalar::Bool)),
        );
        parser.seek_scalar_offset(source.find("{ let local").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved scalar route").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Declare(0, _), Statement::Return(Expr::Binary(_, Kind::EqEq, _, _, _, Type::Bool), _)]));
        parser.sig.return_type = Type::Int(IntTy::I64);
        parser.seek_scalar_offset(source.find("{ return true").unwrap());
        let mismatch = parser.lower_resolved_scalar_body().expect("resolved error route").err().unwrap();
        assert_eq!(mismatch.message, "return type must be i64");
        assert_eq!(mismatch.code.as_deref(), Some("E0204"));

        parser.seek_scalar_offset(source.find("{ if false").unwrap());
        let branches = parser.lower_resolved_scalar_body().expect("resolved branches").unwrap();
        let [Statement::If(_, yes, otherwise)] = branches.as_slice() else { panic!("expected if") };
        let [Statement::If(_, other_yes, other_no)] = otherwise.as_slice() else { panic!("expected else if") };
        for (index, body) in [yes, other_yes, other_no].into_iter().enumerate() {
            assert!(matches!(body.as_slice(), [Statement::Declare(slot, _), Statement::Return(Expr::Variable(read, Type::Int(IntTy::I64), ..), _)] if *slot == index + 1 && slot == read));
        }

        parser.seek_scalar_offset(source.find("{ while true").unwrap());
        let loops = parser.lower_resolved_scalar_body().expect("resolved loops").unwrap();
        let [Statement::While(_, outer), Statement::Return(Expr::Number(7), _)] = loops.as_slice() else {
            panic!("expected loop and return");
        };
        let [Statement::While(_, inner), Statement::Break] = outer.as_slice() else {
            panic!("expected nested loop and break");
        };
        assert!(matches!(inner.as_slice(), [Statement::Continue(None)]));
        parser.seek_scalar_offset(source.find("{ continue; return").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved loop error").err().unwrap();
        assert_eq!(error.message, "'continue' outside of a loop");
        assert_eq!(parser.guards.loop_depth, 0);

        parser.seek_scalar_offset(source.find("{ for i in 2").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved range").unwrap();
        let [Statement::Declare(start, Expr::Number(2)), Statement::Declare(end, Expr::Number(5)), Statement::For(counter, limit, loop_body, label, ..), Statement::Declare(reused, Expr::Number(7)), Statement::Return(Expr::Variable(read, Type::Int(IntTy::I64), ..), _)] = body.as_slice() else {
            panic!("expected range bounds and loop");
        };
        assert_eq!((start, end), (counter, limit));
        assert_eq!(*start, *end + 1);
        assert_ne!(counter, reused);
        assert_eq!(reused, read);
        let [Statement::While(_, inner), Statement::If(_, branch, _)] = loop_body.as_slice() else {
            panic!("expected nested while and conditional");
        };
        assert!(matches!(inner.as_slice(), [Statement::Continue(None)]));
        assert!(matches!(branch.as_slice(), [Statement::Continue(Some(jump))] if jump == label));

        parser.seek_scalar_offset(source.find("{ for j in false").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved range error").err().unwrap();
        assert_eq!(error.message, "range bounds must be i64");

        parser.seek_scalar_offset(source.find("{ var n = 4").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved assignments").unwrap();
        let [Statement::Declare(slot, _), Statement::Assign(plain, Expr::Number(2), false, _, _), Statement::While(_, loop_body), Statement::Return(Expr::Variable(read, Type::Int(IntTy::I64), ..), _)] = body.as_slice() else {
            panic!("expected scalar assignments");
        };
        assert_eq!(slot, plain);
        assert_eq!(slot, read);
        assert!(matches!(loop_body.as_slice(), [Statement::Assign(compound, Expr::Binary(_, Kind::Minus, _, _, _, Type::Int(IntTy::I64)), false, _, _)] if compound == slot));

        parser.seek_scalar_offset(source.find("{ let n = 1").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved immutable assignment").err().unwrap();
        assert_eq!(error.message, "cannot assign to immutable variable 'n'");
        assert_eq!(error.secondary.len(), 1);
        parser.bindings.names.remove("n");

        parser.seek_scalar_offset(source.find("{ print(2);").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved output").unwrap();
        let [Statement::Print(Printed::Expr(Expr::Number(2))), Statement::Assert(Expr::Binary(_, Kind::EqEq, _, _, _, Type::Bool), 1, column), Statement::Return(Expr::Number(0), _)] = body.as_slice() else {
            panic!("expected print, assert, and return");
        };
        assert_eq!(*column, source.find("assert(2 == 2)").unwrap() + 1);
        parser.seek_scalar_offset(source.find("{ assert(5)").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved assert error").err().unwrap();
        assert_eq!(error.message, "assert requires a boolean condition");
        assert_eq!(*parser.current(), Kind::RParen);

        parser.sig.in_main = true;
        parser.seek_scalar_offset(source.find("{ print(23)").unwrap());
        let entry = parser.lower_resolved_scalar_body().expect("resolved entry body").unwrap();
        assert!(matches!(entry.as_slice(), [Statement::Print(Printed::Expr(Expr::Number(23)))]));
        parser.seek_scalar_offset(source.find("{ return true").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved entry return error").err().unwrap();
        assert_eq!(error.message, "return is not supported in main");
        assert_eq!(*parser.current(), Kind::Return);
        parser.sig.in_main = false;

        parser.seek_scalar_offset(source.find("{ return compute(compute").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved direct calls").unwrap();
        let [Statement::Return(Expr::Call(9, args, Type::Int(IntTy::I64), _, _), _)] = body.as_slice() else {
            panic!("expected direct call");
        };
        assert!(matches!(args.as_slice(), [Argument::Value(Expr::Call(9, _, Type::Int(IntTy::I64), _, _))]));
        parser.seek_scalar_offset(source.find("{ return compute(false)").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved call error").err().unwrap();
        assert_eq!(error.message, "argument 1 to 'compute' must be i64");
        assert_eq!(*parser.current(), Kind::RParen);

        parser.seek_scalar_offset(source.find("{ return imported_scalar").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved cross-module call").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Return(Expr::Call(10, _, Type::Int(IntTy::I64), _, _), _)]));
        parser.seek_scalar_offset(source.find("{ return imported_private").unwrap());
        // A private import is admitted by the scan; the lowering reports the
        // typed route's visibility rule.
        let error = parser.lower_resolved_scalar_body().expect("resolved private import").err().unwrap();
        assert!(error.message.contains("is private to"), "{}", error.message);

        parser.seek_scalar_offset(source.find("{ let a = [4, 5]; return a[1]").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved local array").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Array(slot, values, Type::Int(IntTy::I64)), Statement::Return(Expr::Index(read, 2, index, .., Type::Int(IntTy::I64)), _)]
            if slot == read && values.len() == 2 && matches!(**index, Expr::Number(1))));
        parser.seek_scalar_offset(source.find("{ let a = [4, 5]; return a[false]").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved array error").err().unwrap();
        assert_eq!(error.code.as_deref(), Some("E0201"));
        assert_eq!(*parser.current(), Kind::RBracket);
        parser.bindings.names.remove("a");

        parser.seek_scalar_offset(source.find("{ var a = [4, 5]; a[1] = 9").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved array store").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Array(slot, values, Type::Int(IntTy::I64)), Statement::Store(read, 2, store_index, element, .., Type::Int(IntTy::I64)), Statement::Return(Expr::Index(read_back, 2, back_index, .., Type::Int(IntTy::I64)), _)]
            if slot == read && read == read_back && values.len() == 2
                && matches!(store_index, Expr::Number(1)) && matches!(element, Expr::Number(9))
                && matches!(**back_index, Expr::Number(1))));
        parser.bindings.names.remove("a");

        parser.seek_scalar_offset(source.find("{ var a = [4, 5]; a[false]").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved store index error").err().unwrap();
        assert_eq!(error.code.as_deref(), Some("E0201"));
        assert_eq!(*parser.current(), Kind::RBracket);
        parser.bindings.names.remove("a");

        parser.seek_scalar_offset(source.find("{ let a = [4, 5]; a[0] = 9").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved immutable store").err().unwrap();
        assert_eq!(error.message, "cannot assign to immutable variable 'a'");
        assert_eq!(error.secondary.len(), 1);
        parser.bindings.names.remove("a");

        parser.seek_scalar_offset(source.find("{ var a = [4, 5]; a[0] = false").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved store value error").err().unwrap();
        assert_eq!(error.message, "array element type mismatch: expected i64, found bool");
        parser.bindings.names.remove("a");

        parser.seek_scalar_offset(source.find("{ var a = [4, 5]; a[0] += 1").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved compound store").unwrap();
        let [Statement::Array(slot, values, Type::Int(IntTy::I64)), Statement::Declare(temp, Expr::Number(0)), Statement::Store(read, 2, store_index, element, .., Type::Int(IntTy::I64)), Statement::Return(..)] = body.as_slice() else {
            panic!("expected array, index temp, compound store and return");
        };
        assert_eq!(slot, read);
        assert!(matches!(store_index, Expr::Variable(index, ..) if index == temp));
        assert!(matches!(element, Expr::Binary(..)));
        assert_eq!(values.len(), 2);

        let param_offset = source.find("(a: &[i64; 2]").unwrap() + 1;
        let i64_array = Type::ArrayOf(parser.tables.ctx.intern_array_elem(Type::Int(IntTy::I64)), 2);
        parser.bindings.names.insert("a".into(), (0, false, i64_array));
        parser.bindings.binding_ranges.insert(0, param_offset..param_offset + 1);
        parser.seek_scalar_offset(source.find("{ return a[1]").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved array param").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Return(Expr::Index(slot, 2, index, .., Type::Int(IntTy::I64)), _)]
            if *slot == 0 && matches!(**index, Expr::Number(1))));
        let store_param_offset = source[param_offset + 1..].find("(a: &[i64; 2]").unwrap() + param_offset + 2;
        parser.bindings.binding_ranges.insert(0, store_param_offset..store_param_offset + 1);
        parser.seek_scalar_offset(source.find("{ a[0] = 3").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved param store").err().unwrap();
        assert_eq!(error.message, "cannot assign to immutable variable 'a'");
        assert_eq!(error.secondary.len(), 1);
        parser.bindings.names.remove("a");

        let p_offset = source.find("(p: &Point)").unwrap() + 1;
        parser.bindings.names.insert("p".into(), (0, false, Type::StructRef(0)));
        parser.bindings.binding_ranges.insert(0, p_offset..p_offset + 1);
        parser.seek_scalar_offset(source.find("{ return p.x").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved field reads").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Return(Expr::Binary(lhs, Kind::Plus, rhs, ..), _)]
            if matches!(&**lhs, Expr::Field(base, fname, fty)
                if matches!(&**base, Expr::Variable(0, Type::StructRef(0), ..)) && fname == "x" && *fty == Type::Int(IntTy::I64))
                && matches!(&**rhs, Expr::Field(_, fname, fty) if fname == "y" && *fty == Type::Int(IntTy::I64))));
        parser.bindings.names.remove("p");

        let h_offset = source.find("(h: &Holder)").unwrap() + 1;
        parser.bindings.names.insert("h".into(), (0, false, Type::StructRef(3)));
        parser.bindings.binding_ranges.insert(0, h_offset..h_offset + 1);
        parser.seek_scalar_offset(source.find("{ return h.text").unwrap());
        // A string field read is a view, but returning it would move it out of
        // the borrowed struct: the route takes the body and rejects the move.
        let error = parser.lower_resolved_scalar_body().expect("string field return").err().unwrap();
        assert!(error.message.contains("cannot move a field out of a struct"), "{}", error.message);
        parser.bindings.names.remove("h");

        let o_offset = source.find("(o: &Outer)").unwrap() + 1;
        parser.bindings.names.insert("o".into(), (0, false, Type::StructRef(2)));
        parser.bindings.binding_ranges.insert(0, o_offset..o_offset + 1);
        parser.seek_scalar_offset(source.find("{ return o.inner.x").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved nested field read").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Return(Expr::Field(outer, fname, fty), _)]
            if matches!(&**outer, Expr::Field(inner, iname, ifty)
                if matches!(&**inner, Expr::Variable(0, Type::StructRef(2), ..)) && iname == "inner" && *ifty == Type::Struct(1))
                && fname == "x" && *fty == Type::Int(IntTy::I64)));
        parser.bindings.names.remove("o");

        parser.seek_scalar_offset(source.find("{ let p = Point { x: 1").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved construction").unwrap();
        assert!(matches!(body.as_slice(),
            [Statement::Declare(slot, Expr::StructLit(sid, values)),
             Statement::Return(Expr::Binary(l, Kind::Plus, r, ..), frees),
             Statement::Frees(scope_frees)]
            if *sid == 0 && values.len() == 2
                && matches!(&**l, Expr::Field(b, f, t)
                    if f == "x" && *t == Type::Int(IntTy::I64)
                        && matches!(&**b, Expr::Variable(ps, Type::Struct(0), ..) if *ps == *slot))
                && matches!(&**r, Expr::Field(_, f2, t2) if f2 == "y" && *t2 == Type::Int(IntTy::I64))
                && *frees == vec![(*slot, Type::Struct(0))]
                && *scope_frees == vec![(*slot, Type::Struct(0))]));
        parser.bindings.names.remove("p");

        parser.seek_scalar_offset(source.find("{ let g = Guard { id: 1").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved drop construction").unwrap();
        assert!(matches!(body.as_slice(),
            [Statement::Declare(slot, Expr::StructLit(sid, _)),
             Statement::Return(Expr::Field(_, fname, fty), frees),
             Statement::Frees(scope_frees)]
            if *sid == 4 && fname == "id" && *fty == Type::Int(IntTy::I64)
                && *frees == vec![(*slot, Type::Struct(4))]
                && *scope_frees == vec![(*slot, Type::Struct(4))]),
            "a drop-carrying construction is owned and released on every exit path");

        parser.seek_scalar_offset(source.find("{ let wrong = Point").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved constructor field error").err().unwrap();
        assert_eq!(error.message, "field 'x' must be i64");
        assert_eq!(*parser.current(), Kind::Comma);
        for (binding, message) in [
            ("{ let extra", "struct 'Point' has no field 'z'"),
            ("{ let dup", "field 'x' specified twice"),
            ("{ let missing", "missing field 'y' in 'Point' construction"),
        ] {
            parser.seek_scalar_offset(source.find(binding).unwrap());
            let error = parser.lower_resolved_scalar_body().expect("resolved constructor shape error").err().unwrap();
            assert_eq!(error.message, message);
        }
        parser.bindings.names.remove("g");

        parser.seek_scalar_offset(source.find("{ let q = Point { x: 3").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved owned-aggregate call").unwrap();
        assert!(matches!(body.as_slice(),
            [Statement::Declare(q, Expr::StructLit(0, values)),
             Statement::Declare(r, Expr::Call(12, args, Type::Int(IntTy::I64), _, _)),
             Statement::Return(.., frees),
             Statement::Frees(scope_frees)]
            if values.len() == 2
                && matches!(args.as_slice(), [Argument::Value(Expr::Variable(qs, Type::Struct(0), ..))] if *qs == *q)
                && *frees == vec![(*q, Type::Struct(0))]
                && *scope_frees == vec![(*q, Type::Struct(0))]));
        parser.bindings.names.remove("q");
        parser.bindings.names.remove("r");

        parser.seek_scalar_offset(source.find("{ let q = Point { x: 5").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved use after move").expect("use after move lowers so borrowck can reject it");
        assert!(!body.is_empty());
        parser.bindings.names.remove("q");
        parser.bindings.names.remove("r");
        parser.bindings.names.remove("s");

        let b_offset = source.find("(b: bool)").unwrap() + 1;
        parser.bindings.names.insert("b".into(), (5, false, Type::Bool));
        parser.bindings.binding_ranges.insert(5, b_offset..b_offset + 1);
        parser.seek_scalar_offset(source.find("{ unsafe { let a = 1").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved unsafe block").unwrap();
        assert!(matches!(body.as_slice(),
            [Statement::Unsafe(inner), Statement::Return(Expr::Number(2), frees)]
            if matches!(inner.as_slice(), [Statement::Declare(_slot, Expr::Number(1))])
                && frees.is_empty()));
        parser.seek_scalar_offset(source.find("{ let q = Point { x: 7").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved loop move").expect("loop move lowers so borrowck can reject it");
        assert!(!body.is_empty());
        parser.bindings.names.remove("q");
        parser.bindings.names.remove("r");
        parser.bindings.names.remove("b");

        for prefix in [
            "choose[",
            "Pair[i64, vec[f64]] {",
            "Pair[i64, vec[f64]]::",
            "Choice[i64, vec[f64]]::Some",
            "Choice[i64, vec[f64]]::empty",
        ] {
            let target = source.find(prefix).unwrap();
            let ranges = parser.shared_specialization_arguments(target).unwrap();
            let spellings: Vec<_> = ranges.iter().map(|range| &source[range.clone()]).collect();
            assert_eq!(spellings, ["i64", "vec[f64]"]);
        }

        let target = source.find("*const shared").unwrap();
        parser.cursor.pos = parser.cursor.tokens.partition_point(|token| token.offset < target);
        assert_eq!(parser.shared_pointer_cast_qualifier(), Some(false));
        assert_eq!(parser.pointer_cast_pointee(None).unwrap(), (false, Type::Shared(parser.tables.ctx.intern_shared(Type::Int(IntTy::I64)))));
        assert_eq!(*parser.current(), Kind::Semi);

        for (prefix, expected) in [("|| -> i64", "i64"), ("|x: i64|", "bool")] {
            let offset = source.find(prefix).unwrap();
            parser.cursor.pos = parser.cursor.tokens.partition_point(|token| token.offset < offset);
            let header = parser.shared_closure_header().unwrap();
            let ae_syntax::expression::ExpressionKind::Closure { params, return_type, .. } = &header.kind else {
                unreachable!("closure header index");
            };
            assert_eq!(&source[return_type.clone()], expected);
            if expected == "bool" {
                assert_eq!(params[0].name, "x");
                assert_eq!(&source[params[0].ty.clone()], "i64");
            } else {
                assert!(params.is_empty());
            }
        }
        let inline = source.find("task_spawn(ex, ||").unwrap() + "task_spawn(ex, ".len();
        parser.seek_scalar_offset(inline);
        assert!(matches!(parser.spawn_callable_with(None, &std::collections::HashMap::new()), Ok((Expr::ClosureLit(id), Type::Closure(ty))) if id == ty));
        assert_eq!(*parser.current(), Kind::RParen);

        parser.bindings.names.insert("flag".into(), (7, false, Type::Bool));
        let print_token = parser.cursor.tokens.partition_point(|token| token.offset < source.find("print(flag)").unwrap());
        let condition_token = parser.cursor.tokens.partition_point(|token| token.offset < source.find("if flag").unwrap() + 3);
        let binding = source.find("flag").unwrap();
        parser.bindings.binding_ranges.insert(7, binding..binding + 4);

        parser.cursor.pos = print_token + 2;
        assert!(parser.lower_shared_value(Some(Kind::Semi), false).is_none());
        assert_eq!(parser.cursor.pos, print_token + 2);

        parser.cursor.pos = condition_token;
        assert!(matches!(
            parser.lower_shared_value(Some(Kind::LBrace), false),
            Some((Expr::Variable(7, Type::Bool, _, _), Type::Bool)),
        ));
        assert_eq!(*parser.current(), Kind::LBrace);


        let vector_offset = source.find("vec[1.0").unwrap();
        parser.cursor.pos = parser.cursor.tokens.partition_point(|token| token.offset < vector_offset);
        let vec_f64 = Type::Vector(parser.tables.ctx.intern_vector_elem(Type::Float(FloatTy::F64)));
        assert!(matches!(
            parser.lower_shared_value(Some(Kind::Semi), true),
            Some((Expr::VecLit(values, ty, _, _), ret_ty)) if ty == vec_f64 && ret_ty == vec_f64 && values.len() == 2
        ));
        let binding = source.find("var value").unwrap() + 4;
        parser.bindings.names.insert("value".into(), (12, true, Type::Bool));
        parser.bindings.binding_ranges.insert(12, binding..binding + 5);
        for (prefix, mutable) in [("&value", false), ("&mut value", true)] {
            let cast = source.find(prefix).unwrap();
            parser.cursor.pos = parser.cursor.tokens.partition_point(|token| token.offset < cast);
            assert!(matches!(
                parser.lower_shared_value(Some(Kind::Semi), false),
                Some((Expr::BorrowAs(operand, actual, 1, column), ty))
                    if matches!(*operand, Expr::Variable(12, Type::Bool, _, _))
                        && actual == mutable && matches!(ty, Type::PtrMut(_)) == mutable
                        && column == cast + 1
            ));
            assert_eq!(*parser.current(), Kind::Semi);
        }

        parser.bindings.names.get_mut("value").unwrap().1 = false;
        let cast = source.find("&mut value").unwrap();
        let start = parser.cursor.tokens.partition_point(|token| token.offset < cast);
        parser.cursor.pos = start;
        assert!(parser.lower_shared_value(Some(Kind::Semi), false).is_none());
        assert_eq!(parser.cursor.pos, start);

        let binding = source.find("let raw").unwrap() + 4;
        let raw = Type::Ptr(parser.tables.ctx.intern_pointee(Type::Bool));
        parser.bindings.names.insert("raw".into(), (13, false, raw));
        parser.bindings.binding_ranges.insert(13, binding..binding + 3);
        let cast = source.find("raw as").unwrap();
        parser.cursor.pos = parser.cursor.tokens.partition_point(|token| token.offset < cast);
        assert!(matches!(
            parser.lower_shared_value(Some(Kind::Semi), false),
            Some((Expr::PtrCast(operand, true, id, _, column), Type::PtrMut(pointee)))
                if matches!(*operand, Expr::Variable(13, ty, _, _) if ty == raw)
                    && id == pointee && parser.tables.ctx.ptr_pointee(id) == Type::Float(FloatTy::F64)
                    && column == cast + "raw as *mut f64;".len()
        ));
        assert_eq!(*parser.current(), Kind::Semi);
}
