use crate::frontend::*;

pub(super) fn run(parser: &mut Parser<'_>, source: &str) {
        let start = source.find("raw_param:").unwrap();
        parser.bindings.names.insert("raw_param".into(), (85, false, Type::PtrMut(parser.tables.ctx.intern_pointee(Type::Int(IntTy::I64)))));
        parser.bindings.binding_ranges.insert(85, start..start + "raw_param".len());
        parser.seek_scalar_offset(source.find("{ unsafe { *raw_param").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved pointer store").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Unsafe(inner), Statement::Return(..)]
            if matches!(inner.as_slice(), [Statement::PtrStore(85, Expr::Number(7), ..)])));
        parser.bindings.names.remove("raw_param");
        parser.bindings.binding_ranges.remove(&85);
        let start = source.find("read_param:").unwrap();
        parser.bindings.names.insert("read_param".into(), (86, false, Type::Ptr(parser.tables.ctx.intern_pointee(Type::Int(IntTy::I64)))));
        parser.bindings.binding_ranges.insert(86, start..start + "read_param".len());
        parser.seek_scalar_offset(source.find("{ unsafe { return read_param").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved pointer read").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Unsafe(inner)]
            if matches!(inner.as_slice(), [Statement::Return(Expr::DerefPtr(..), _)])));
        parser.bindings.names.remove("read_param");
        parser.bindings.binding_ranges.remove(&86);
        parser.seek_scalar_offset(source.find("{ var pointee = 1").unwrap());
        let next_var = parser.bindings.next_var;
        let body = parser.lower_resolved_scalar_body().expect("resolved local pointer body").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Declare(_, Expr::Number(1)), Statement::Declare(pointer, Expr::BorrowAs(_, true, ..)), Statement::Unsafe(inner)]
            if matches!(inner.as_slice(), [Statement::PtrStore(slot, Expr::Number(7), ..), Statement::Return(Expr::DerefPtr(..), _)] if slot == pointer)));
        parser.bindings.next_var = next_var;
        let start = source.find("vector_arg:").unwrap();
        let vec_f64_ref = Type::VectorRef(parser.tables.ctx.intern_vector_elem(Type::Float(FloatTy::F64)));
        parser.bindings.names.insert("vector_arg".into(), (87, false, vec_f64_ref));
        parser.bindings.binding_ranges.insert(87, start..start + "vector_arg".len());
        parser.sig.return_type = Type::Float(FloatTy::F64);
        parser.seek_scalar_offset(source.find("{ var total = 0.0").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved vector loop").unwrap();
        assert!(matches!(body.as_slice(), [_, _, _, Statement::LoopBorrow(..), Statement::For(_, _, inner, ..), Statement::LoopRelease(_), Statement::Return(..)]
            if matches!(inner.first(), Some(Statement::Declare(_, Expr::VecIndex(87, _, _, _, true, Type::Float(FloatTy::F64)))))));
        parser.sig.return_type = Type::Int(IntTy::I64);
        parser.bindings.names.remove("vector_arg");
        parser.bindings.binding_ranges.remove(&87);
        parser.seek_scalar_offset(source.find("{ let empty_vec =").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved owning vector loop").unwrap();
        let vec_i64 = Type::Vector(parser.tables.ctx.intern_vector_elem(Type::Int(IntTy::I64)));
        assert!(matches!(body.as_slice(), [Statement::Declare(vector, Expr::VecLit(values, ty, ..)), _, _, Statement::LoopBorrow(..), Statement::For(_, _, inner, ..), Statement::LoopRelease(_), Statement::Return(_, owned), Statement::Frees(_)]
            if *ty == vec_i64 && values.is_empty() && owned.contains(&(*vector, vec_i64))
                && matches!(inner.first(), Some(Statement::Declare(_, Expr::VecIndex(source, _, _, _, false, Type::Int(IntTy::I64)))) if source == vector)));
        parser.seek_scalar_offset(source.find("{ spawn(").unwrap());
        // A bare non-unit `spawn(..)` statement still lowers so borrowck can
        // run; the typed route's `?` rule is deferred until after that check.
        let body = parser.lower_resolved_scalar_body().expect("resolved spawn statement").expect("spawn statement lowers");
        assert!(!body.is_empty());
        assert!(parser.tables.ctx.take_deferred_stmt_error().is_some_and(|error| error.message.contains("must end with '?'")));
        let start = source.find("words: &vec[string]").unwrap();
        let vec_str_ref = Type::VectorRef(parser.tables.ctx.intern_vector_elem(Type::String));
        parser.bindings.names.insert("words".into(), (88, false, vec_str_ref));
        parser.bindings.binding_ranges.insert(88, start..start + "words".len());
        parser.seek_scalar_offset(source.find("{ for word in words").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved string vector loop").unwrap();
        assert!(matches!(body.as_slice(), [_, _, Statement::LoopBorrow(..), Statement::For(_, _, inner, ..), Statement::LoopRelease(_), Statement::Return(..)]
            if matches!(inner.as_slice(), [Statement::Declare(slot, Expr::StrVecIndex(88, _, _, _, true)),
                Statement::Print(Printed::Expr(Expr::Variable(read, Type::StrView, ..)))] if slot == read)));
        parser.bindings.names.remove("words");
        parser.bindings.binding_ranges.remove(&88);
        parser.seek_scalar_offset(source.find("{ let text_base").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved token loop").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Declare(base, Expr::StrLit(..)),
            Statement::Declare(cursor, Expr::Tokens(source, None, ..)), Statement::LoopBorrow(..), Statement::ForTokens(read, ..), Statement::LoopRelease(_), ..]
            if base == source && cursor == read));
        assert!(parser.legacy_borrow.borrows.is_empty());
        parser.seek_scalar_offset(source.find("{ let pieces = split").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved local string vector loop").unwrap();
        let vec_str = Type::Vector(parser.tables.ctx.intern_vector_elem(Type::String));
        assert!(matches!(body.as_slice(), [Statement::Declare(vector, Expr::Split(..)), _, _, Statement::LoopBorrow(..), Statement::For(_, _, inner, ..), Statement::LoopRelease(_), Statement::Return(_, owned), Statement::Frees(_)]
            if owned.contains(&(*vector, vec_str))
                && matches!(inner.first(), Some(Statement::Declare(_, Expr::StrVecIndex(source, _, _, _, false))) if source == vector)));
        parser.bindings.next_var = next_var;
        parser.guards.next_label = 0;
        parser.tables.generics.names.insert("CachedBox".into(), 0);
        parser.tables.generics.defs.push(GenericEnum {
            name: "CachedBox".into(), params: vec!["T".into()],
            variants: vec![("Item".into(), vec![Payload::Param(0)])],
            file: "case.ae".into(), public: false, is_copy: false,
        });
        let payload = source.find("specialized_text:").unwrap();
        parser.bindings.names.insert("specialized_text".into(), (82, false, Type::String));
        parser.bindings.binding_ranges.insert(82, payload..payload + "specialized_text".len());
        let variant = source.find("CachedBox[string]::Item").unwrap();
        parser.seek_scalar_offset(variant);
        let start = parser.cursor.pos;
        assert!(parser.lower_shared_value(Some(Kind::Semi), true).is_none());
        assert_eq!(parser.cursor.pos, start);
        assert!(!parser.legacy_borrow.moved.contains(&82));
        let eid = parser.instantiate_enum(0, vec![Type::String], variant).unwrap();
        parser.seek_scalar_offset(variant);
        assert!(matches!(
            parser.lower_shared_value(Some(Kind::Semi), true),
            Some((Expr::EnumLit(_, actual, 0, payload), Type::Enum(_, ty)))
                if actual == eid && ty == eid && matches!(payload.as_slice(), [Expr::Variable(82, Type::String, ..)])
        ));
        assert!(parser.legacy_borrow.moved.remove(&82));
        parser.bindings.names.remove("specialized_text");
        parser.bindings.binding_ranges.remove(&82);
        parser.tables.generics.struct_names.insert("CachedRecord".into(), 0);
        parser.tables.generics.struct_defs.push(GenericStruct {
            name: "CachedRecord".into(), params: vec!["T".into()],
            fields: vec![("value".into(), Payload::Param(0)), ("count".into(), Payload::Concrete(Type::Int(IntTy::I64)))],
            file: "case.ae".into(), public: false, is_copy: false,
        });
        let payload = source.find("record_text:").unwrap();
        parser.bindings.names.insert("record_text".into(), (83, false, Type::String));
        parser.bindings.binding_ranges.insert(83, payload..payload + "record_text".len());
        let constructor = source.find("CachedRecord[string] { count").unwrap();
        parser.seek_scalar_offset(constructor);
        let start = parser.cursor.pos;
        assert!(parser.lower_shared_value(Some(Kind::Semi), true).is_none());
        assert_eq!(parser.cursor.pos, start);
        assert!(!parser.legacy_borrow.moved.contains(&83));
        let sid = parser.instantiate_struct(0, vec![Type::String], constructor).unwrap();
        parser.seek_scalar_offset(constructor);
        assert!(matches!(
            parser.lower_shared_value(Some(Kind::Semi), true),
            Some((Expr::StructLit(actual, fields), Type::Struct(ty)))
                if actual == sid && ty == sid
                    && matches!(fields.as_slice(), [Expr::Variable(83, Type::String, ..), Expr::Number(2)])
        ));
        assert!(parser.legacy_borrow.moved.remove(&83));
        parser.bindings.names.remove("record_text");
        parser.bindings.binding_ranges.remove(&83);
        let definition = source.find("(generic_value: T)").unwrap();
        parser.tables.generics.fn_names.insert("generic_scalar".into(), 0);
        parser.tables.generics.fn_defs.push(GenericFn {
            name: "generic_scalar".into(), bindings: None, returns: None, params: vec!["T".into()],
            bounds: vec![vec![]], trait_bounds: vec![vec![]],
            start: parser.cursor.tokens.partition_point(|token| token.offset < definition),
            tokens: Rc::clone(&parser.cursor.tokens), source: Rc::clone(&parser.cursor.shared_source),
            file: "case.ae".into(), public: false,
        });
        let payload = source.find("call_text:").unwrap();
        parser.bindings.names.insert("call_text".into(), (84, false, Type::String));
        parser.bindings.binding_ranges.insert(84, payload..payload + "call_text".len());
        let call = source.find("generic_scalar[string](call_text)").unwrap();
        parser.seek_scalar_offset(call);
        let start = parser.cursor.pos;
        assert!(parser.lower_shared_value(Some(Kind::Semi), true).is_none());
        assert_eq!(parser.cursor.pos, start);
        assert!(!parser.legacy_borrow.moved.contains(&84));
        let (id, params, _) = parser.instantiate_fn(0, vec![Type::String], call).unwrap();
        let _ = &params;
        parser.seek_scalar_offset(call);
        assert!(matches!(
            parser.lower_shared_value(Some(Kind::Semi), true),
            Some((Expr::Call(actual, arguments, Type::String, _, _), Type::String))
                if actual == id && matches!(arguments.as_slice(), [Argument::Value(Expr::Variable(84, Type::String, ..))])
        ));
        assert!(parser.legacy_borrow.moved.remove(&84));
        parser.bindings.names.remove("call_text");
        parser.bindings.binding_ranges.remove(&84);
        let mut imported = parser.tables.generics.fn_defs[0].clone();
        imported.name = "imported_generic".into();
        imported.file = "imported.ae".into();
        imported.public = true;
        parser.tables.generics.fn_names.insert(imported.name.clone(), 1);
        parser.tables.generics.fn_defs.push(imported);
        let offset = source.find("imported_generic[i64](7)").unwrap();
        let (id, _, _) = parser.instantiate_fn(1, vec![Type::Int(IntTy::I64)], offset).unwrap();
        parser.seek_scalar_offset(offset);
        assert!(matches!(
            parser.lower_shared_value(Some(Kind::Semi), false),
            Some((Expr::Call(actual, _, Type::Int(IntTy::I64), _, _), Type::Int(IntTy::I64))) if actual == id
        ));
        parser.tables.generics.fn_defs[1].public = false;
        parser.seek_scalar_offset(offset);
        let start = parser.cursor.pos;
        assert!(parser.lower_shared_value(Some(Kind::Semi), false).is_none());
        assert_eq!(parser.cursor.pos, start);
        let capture_start = source.find("captured_scalar:").unwrap();
        parser.bindings.names.insert("captured_scalar".into(), (80, true, Type::Int(IntTy::I64)));
        parser.seek_scalar_offset(source.find("{ return captured_scalar;").unwrap());
        let closure = parser.lower_resolved_body_with_captures(&[(80, capture_start)])
            .expect("resolved emitted closure body").unwrap();
        assert!(matches!(closure.as_slice(), [Statement::Return(Expr::Variable(80, Type::Int(IntTy::I64), ..), _)]));
        parser.bindings.names.remove("captured_scalar");
        // A captured owned string flows through the capture slot: the
        // resolver records the capture and the route re-admits its read.
        let keep_start = source.find("let keep =").unwrap() + 4;
        parser.bindings.names.insert("keep".into(), (82, false, Type::StrView));
        parser.seek_scalar_offset(source.find("|| -> i64 { print(keep)").unwrap() + 10);
        let closure = parser.lower_resolved_body_with_captures(&[(82, keep_start)])
            .expect("resolved string-capture closure body").unwrap();
        assert!(matches!(closure.as_slice(), [Statement::Print(Printed::Expr(Expr::Variable(82, Type::StrView, ..))),
            Statement::Return(Expr::Number(0), _)]));
        // A captured owned string is the value-capture (FnOnce) shape: the read
        // lowers, and the capture is released unless the body moved it out.
        parser.bindings.names.insert("keep".into(), (82, false, Type::String));
        parser.seek_scalar_offset(source.find("{ print(keep)").unwrap());
        let captured = parser.lower_resolved_body_with_captures(&[(82, keep_start)])
            .expect("resolved owned-string capture").unwrap();
        assert!(matches!(captured.first(),
            Some(Statement::Print(Printed::Expr(Expr::Variable(82, Type::String, ..))))));
        parser.bindings.names.remove("keep");
        let numbers_start = source.find("let numbers = vec[10, 20]").unwrap() + 4;
        let vector_body = source.find("{ print(numbers[1])").unwrap();
        let vec_i64_ref = Type::VectorRef(parser.tables.ctx.intern_vector_elem(Type::Int(IntTy::I64)));
        let vec_f64_ref = Type::VectorRef(parser.tables.ctx.intern_vector_elem(Type::Float(FloatTy::F64)));
        for (capture_type, element) in [(vec_i64_ref, Type::Int(IntTy::I64)), (vec_f64_ref, Type::Float(FloatTy::F64))] {
            parser.bindings.names.insert("numbers".into(), (82, false, capture_type));
            parser.seek_scalar_offset(vector_body);
            let closure = parser.lower_resolved_body_with_captures(&[(82, numbers_start)])
                .expect("resolved numeric vector-capture closure body").unwrap();
            assert!(matches!(closure.as_slice(),
                [Statement::Print(Printed::Expr(Expr::VecIndex(82, _, _, _, true, actual))),
                 Statement::Return(Expr::Number(0), _)] if *actual == element));
        }
        // An owning value capture moves the vector into the closure's slot;
        // the element read is a borrowed index into that slot, and the
        // body's own Frees releases the slot after the call (FnOnce).
        let vec_i64 = Type::Vector(parser.tables.ctx.intern_vector_elem(Type::Int(IntTy::I64)));
        parser.bindings.names.insert("numbers".into(), (82, false, vec_i64));
        parser.seek_scalar_offset(vector_body);
        let closure = parser.lower_resolved_body_with_captures(&[(82, numbers_start)])
            .expect("resolved owning numeric vector-capture closure body").unwrap();
        assert!(matches!(closure.as_slice(),
            [Statement::Print(Printed::Expr(Expr::VecIndex(82, _, _, _, false, Type::Int(IntTy::I64)))),
             Statement::Return(Expr::Number(0), _)]), "{closure:?}");
        parser.bindings.names.remove("numbers");
        // A borrowed string-vector capture: its element read is a view.
        let labels_start = source.find("let labels = vec[").unwrap() + 4;
        let vec_str_ref = Type::VectorRef(parser.tables.ctx.intern_vector_elem(Type::String));
        parser.bindings.names.insert("labels".into(), (83, false, vec_str_ref));
        parser.seek_scalar_offset(source.find("{ print(labels[0])").unwrap());
        let closure = parser.lower_resolved_body_with_captures(&[(83, labels_start)])
            .expect("resolved borrowed string-vector capture").unwrap();
        assert!(matches!(closure.as_slice(),
            [Statement::Print(Printed::Expr(Expr::StrVecIndex(83, _, _, _, true))),
             Statement::Return(Expr::Number(0), _)]), "{closure:?}");
        parser.bindings.names.remove("labels");
        // An owning string-vector capture: the element read comes from the
        // closure's own slot (by_ref=false). The caller (closure_body)
        // appends the scope's Frees, which releases the vector and its
        // elements after the call.
        let vec_str = Type::Vector(parser.tables.ctx.intern_vector_elem(Type::String));
        parser.bindings.names.insert("labels".into(), (84, false, vec_str));
        parser.seek_scalar_offset(source.find("{ print(labels[0])").unwrap());
        let closure = parser.lower_resolved_body_with_captures(&[(84, labels_start)])
            .expect("resolved owning string-vector capture").unwrap();
        assert!(matches!(closure.as_slice(),
            [Statement::Print(Printed::Expr(Expr::StrVecIndex(84, _, _, _, false))),
             Statement::Return(Expr::Number(0), _)]), "{closure:?}");
        parser.bindings.names.remove("labels");
        let generic_binding = source.find("generic_value:").unwrap();
        let body = source.find("{ return generic_value;").unwrap();
        for ty in [Type::Int(IntTy::I64), Type::Bool] {
            parser.sig.subst.insert("T".into(), ty);
            parser.sig.return_type = ty;
            parser.bindings.names.insert("generic_value".into(), (80, false, ty));
            parser.bindings.binding_ranges.insert(80, generic_binding..generic_binding + "generic_value".len());
            parser.seek_scalar_offset(body);
            let lowered = parser.lower_resolved_scalar_body().expect("resolved generic instance").unwrap();
            assert!(matches!(lowered.as_slice(), [Statement::Return(Expr::Variable(80, actual, ..), _)] if *actual == ty));
        }
        parser.bindings.names.remove("generic_value");
        let method_binding = source.find("method_value:").unwrap();
        parser.sig.return_type = Type::Int(IntTy::I64);
        parser.sig.subst.insert("T".into(), Type::Int(IntTy::I64));
        parser.sig.impl_self = Some(Type::Struct(0));
        parser.bindings.names.insert("method_value".into(), (80, false, Type::Int(IntTy::I64)));
        parser.bindings.binding_ranges.insert(80, method_binding..method_binding + "method_value".len());
        parser.seek_scalar_offset(source.find("{ return method_value;").unwrap());
        let lowered = parser.lower_resolved_scalar_body().expect("resolved generic associated body").unwrap();
        assert!(matches!(lowered.as_slice(), [Statement::Return(Expr::Variable(80, Type::Int(IntTy::I64), ..), _)]));
        parser.bindings.names.remove("method_value");
        let receiver_binding = source.find("get(&self)").unwrap() + "get(&".len();
        let instance = parser.tables.structs.len();
        parser.tables.structs.push(StructDef {
            name: "ScalarBox[i64]".into(), fields: vec![("item".into(), Type::Int(IntTy::I64))],
            file: "case.ae".into(), public: false, repr_c: false, is_copy: false, drop_fn: None, drop_returns_unit: false,
        });
        let receiver = Type::StructRef(instance);
        parser.sig.receiver = Some(receiver);
        parser.bindings.names.insert("self".into(), (80, false, receiver));
        parser.bindings.binding_ranges.insert(80, receiver_binding..receiver_binding + "self".len());
        let receiver_body = source.find("{ return self.item;").unwrap();
        parser.seek_scalar_offset(receiver_body);
        let lowered = parser.lower_resolved_scalar_body().expect("resolved generic receiver body").unwrap();
        assert!(matches!(lowered.as_slice(), [Statement::Return(Expr::Field(base, name, Type::Int(IntTy::I64)), _)]
            if name == "item" && matches!(**base, Expr::Variable(80, actual, ..) if actual == receiver)));
        let setter_binding = source.find("set(&mut self").unwrap() + "set(&mut ".len();
        let value_binding = source.find("new_value:").unwrap();
        let setter_body = source.find("{ self.item = new_value;").unwrap();
        let mutable_receiver = Type::StructMut(instance);
        parser.sig.receiver = Some(mutable_receiver);
        parser.bindings.names.insert("self".into(), (80, true, mutable_receiver));
        parser.bindings.names.insert("new_value".into(), (81, false, Type::Int(IntTy::I64)));
        parser.bindings.binding_ranges.insert(80, setter_binding..setter_binding + "self".len());
        parser.bindings.binding_ranges.insert(81, value_binding..value_binding + "new_value".len());
        parser.seek_scalar_offset(setter_body);
        let lowered = parser.lower_resolved_scalar_body().expect("resolved generic receiver store").unwrap();
        assert!(matches!(lowered.as_slice(), [Statement::FieldStore(80, path, Type::Int(IntTy::I64), Expr::Variable(81, Type::Int(IntTy::I64), ..), actual, _), Statement::Return(Expr::Field(..), _)]
            if path.len() == 1 && path[0].0 == "item" && *actual == mutable_receiver));
        parser.bindings.names.insert("new_value".into(), (81, false, Type::Bool));
        parser.seek_scalar_offset(setter_body);
        let error = parser.lower_resolved_scalar_body().expect("resolved setter error").err().unwrap();
        assert_eq!(error.message, "field 'item' must be i64");
        assert_eq!(*parser.current(), Kind::Return);
        parser.bindings.names.remove("new_value");
        parser.bindings.binding_ranges.remove(&81);
        let owned_binding = source.find("consume_box(self)").unwrap() + "consume_box(".len();
        let owned_body = source.find("consume_box(self) -> T {").unwrap() + "consume_box(self) -> T ".len();
        let owned_receiver = Type::Struct(instance);
        parser.sig.receiver = Some(owned_receiver);
        parser.bindings.names.insert("self".into(), (80, false, owned_receiver));
        parser.bindings.binding_ranges.insert(80, owned_binding..owned_binding + "self".len());
        parser.bindings.scopes.push(vec![(80, owned_receiver)]);
        parser.seek_scalar_offset(owned_body);
        let lowered = parser.lower_resolved_scalar_body().expect("resolved owned receiver body").unwrap();
        assert!(matches!(lowered.as_slice(), [Statement::Return(Expr::Field(..), owned)]
            if owned == &[(80, owned_receiver)]));
        parser.bindings.scopes.pop();
        let transfer_binding = source.find("round_trip(self,").unwrap() + "round_trip(".len();
        let route_binding = source.find("route:").unwrap();
        parser.sig.return_type = owned_receiver;
        parser.bindings.binding_ranges.insert(80, transfer_binding..transfer_binding + "self".len());
        parser.bindings.names.insert("route".into(), (81, false, Type::Bool));
        parser.bindings.binding_ranges.insert(81, route_binding..route_binding + "route".len());
        parser.bindings.scopes.push(vec![(80, owned_receiver)]);
        parser.seek_scalar_offset(source.find("{ if route").unwrap());
        let lowered = parser.lower_resolved_scalar_body().expect("resolved owning transfer").unwrap();
        let [Statement::If(_, yes, no)] = lowered.as_slice() else { panic!("expected both return branches") };
        for branch in [yes, no] {
            assert!(matches!(branch.as_slice(), [Statement::Return(Expr::Variable(80, ty, ..), owned)]
                if *ty == owned_receiver && owned == &[(80, owned_receiver)]));
        }
        // The return's frees list records the transfer and the drops pass
        // rewrites it from its own dataflow. The moved flag is restored, so a
        // statement on a path after the early return still sees the receiver
        // live.
        assert!(!parser.legacy_borrow.moved.contains(&80));
        parser.bindings.scopes.pop();
        parser.bindings.names.remove("route");
        parser.bindings.binding_ranges.remove(&81);
        parser.sig.return_type = Type::Int(IntTy::I64);
        parser.tables.functions.insert("take_box".into(), Signature {
            id: 13, params: vec![owned_receiver], ret: Type::Int(IntTy::I64), file: "case.ae".into(),
            public: false, extern_c: false,
        });
        let send_binding = source.find("send(self)").unwrap() + "send(".len();
        parser.bindings.binding_ranges.insert(80, send_binding..send_binding + "self".len());
        parser.seek_scalar_offset(source.find("{ return take_box((self));").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved receiver argument").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Return(Expr::Call(13, args, Type::Int(IntTy::I64), _, _), _)]
            if matches!(args.as_slice(), [Argument::Value(Expr::Variable(80, ty, ..))] if *ty == owned_receiver)));
        // The argument move belongs to the return path: the dispatcher
        // restores it once the statement is built.
        assert!(!parser.legacy_borrow.moved.contains(&80));
        let twice_binding = source.find("send_twice(self)").unwrap() + "send_twice(".len();
        let next_slot = parser.bindings.next_var;
        parser.bindings.binding_ranges.insert(80, twice_binding..twice_binding + "self".len());
        parser.seek_scalar_offset(source.find("{ let sent = take_box(self)").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved moved receiver").expect("use after move lowers so borrowck can reject it");
        assert!(!body.is_empty());
        assert!(parser.legacy_borrow.moved.contains(&80));
        parser.legacy_borrow.moved.remove(&80);
        parser.bindings.names.remove("sent");
        parser.bindings.binding_ranges.remove(&next_slot);
        parser.bindings.next_var = next_slot;
        parser.sig.receiver = Some(receiver);
        parser.bindings.names.insert("self".into(), (80, false, receiver));
        parser.bindings.binding_ranges.insert(80, receiver_binding..receiver_binding + "self".len());
        parser.tables.structs[instance].fields[0].1 = Type::String;
        parser.seek_scalar_offset(receiver_body);
        // A string receiver field reads as a borrowed view on this route: the
        // body is taken (the field read lowers, or the shape check answers)
        // rather than handed back whole to the typed parser.
        assert!(parser.lower_resolved_scalar_body().is_some(), "a string receiver field no longer forces the typed route");
        parser.tables.structs.pop();
        parser.sig.receiver = None;
        parser.bindings.names.remove("self");
        parser.sig.subst.clear();
        parser.sig.impl_self = None;
        parser.bindings.binding_ranges.remove(&80);
}
