use super::*;
mod control_and_shared;
mod decl_attributes;
mod pointers_and_closures;

#[test]
    pub(super) fn scalar_output_matches_resolver_definition_to_live_slot() {
        let source = "struct Point { x: i64, y: i64 } struct Inner { x: i64 } struct Outer { inner: Inner, tag: i64 } struct Holder { ready: bool, text: string } struct Guard { id: i64 } fn scalar() -> bool { let local = (2 + 3) * 4; return local == 20; } fn mismatch() -> i64 { return true; } fn branches() -> i64 { if false { let same = 1; return same; } else if true { let same = 2; return same; } else { let same = 3; return same; } } fn loops() -> i64 { while true { while false { continue; } break; } return 7; } fn bad_loop() -> i64 { continue; return 0; } fn ranges() -> i64 { for i in 2..5 { while false { continue; } if i == 3 { continue; } } let i = 7; return i; } fn bad_range() -> i64 { for j in false..5 {} return 0; } fn countdown() -> i64 { var n = 4; n = 2; while n > 0 { n -= 1; } return n; } fn frozen() -> i64 { let n = 1; n = 2; return n; } fn output() -> i64 { print(2); assert(2 == 2); return 0; } fn bad_assert() -> i64 { assert(5); return 0; } fn entry_shape() -> i64 { print(23); } fn calls() -> i64 { return compute(compute(2)); } fn wrong_call() -> i64 { return compute(false); } fn cross_module() -> i64 { return imported_scalar(2); } fn private_module() -> i64 { return imported_private(3); } fn local_array() -> i64 { let a = [4, 5]; return a[1]; } fn bad_array() -> i64 { let a = [4, 5]; return a[false]; } fn local_array_store() -> i64 { var a = [4, 5]; a[1] = 9; return a[1]; } fn bad_store() -> i64 { var a = [4, 5]; a[false] = 1; return a[0]; } fn frozen_store() -> i64 { let a = [4, 5]; a[0] = 9; return a[0]; } fn bad_store_value() -> i64 { var a = [4, 5]; a[0] = false; return a[0]; } fn compound_store() -> i64 { var a = [4, 5]; a[0] += 1; return a[0]; } fn array_param(a: &[i64; 2]) -> i64 { return a[1]; } fn array_param_store(a: &[i64; 2]) -> i64 { a[0] = 3; return 0; } fn field_read(p: &Point) -> i64 { return p.x + p.y; } fn field_text(h: &Holder) -> i64 { return h.text; } fn nested_read(o: &Outer) -> i64 { return o.inner.x; } fn make_point() -> i64 { let p = Point { x: 1, y: 2 }; return p.x + p.y; } fn make_guard() -> i64 { let g = Guard { id: 1 }; return g.id; } fn consume_point(p: Point) -> i64 { return p.x; } fn pass_point() -> i64 { let q = Point { x: 3, y: 4 }; let r = consume_point(q); return r + 1; } fn pass_twice() -> i64 { let q = Point { x: 5, y: 6 }; let r = consume_point(q); let s = consume_point(q); return r + s; } fn loop_move(b: bool) -> i64 { let q = Point { x: 7, y: 8 }; while b { let r = consume_point(q); } return 0; } fn unsafe_wrap() -> i64 { unsafe { let a = 1; } return 2; } fn compute(x: i64) -> i64 { return x; } fn consume(s: string) -> i64 { return 1; } fn main() { let text = \"hello\"; let flag = true; var value = flag; if flag {} print(flag); print(compute(2)); assert(consume(text)); print(consume(text)); let v = vec[1.0, 2.0]; print(vec[1]); print(v[0]); let raw = &value as *const bool; let view = raw as *mut f64; let write = &mut value as *mut bool; print(compute(choose[i64, vec[f64]](2, vec[1.0]))); let pair = Pair[i64, vec[f64]] { first: 1, second: vec[1.0] }; let made = Pair[i64, vec[f64]]::new(); let variant = Choice[i64, vec[f64]]::Some(1); let empty = Choice[i64, vec[f64]]::empty(); let compound = raw as *const shared[i64]; task_spawn(ex, || -> i64 { return 0; }); let closure = |x: i64| -> bool { return x == 0; }; }";
        let source = format!("{source} fn generic_scalar[T](generic_value: T) -> T {{ return generic_value; }}");
        let source = format!("{source} fn closure_owner(captured_scalar: i64) -> i64 {{ let f = || -> i64 {{ return captured_scalar; }}; return f(); }} fn closure_text() -> i64 {{ let keep = \"world\"; let g = || -> i64 {{ print(keep); return 0; }}; return g(); }} fn closure_vector() -> i64 {{ let numbers = vec[10, 20]; let get = || -> i64 {{ print(numbers[1]); return 0; }}; return get(); }} fn closure_words() -> i64 {{ let labels = vec[\"aa\", \"bb\"]; let pick = || -> i64 {{ print(labels[0]); return 0; }}; return pick(); }}");
        let source = format!("{source} struct ScalarBox[T] {{ item: T }} impl ScalarBox[T] {{ fn scalar_identity(method_value: T) -> T {{ return method_value; }} fn get(&self) -> T {{ return self.item; }} fn set(&mut self, new_value: T) -> T {{ self.item = new_value; return self.item; }} fn consume_box(self) -> T {{ return self.item; }} }}");
        let source = format!("{source} impl ScalarBox[T] {{ fn round_trip(self, route: bool) -> Self {{ if route {{ return self; }} else {{ return (self); }} }} }}");
        let source = format!("{source} fn take_box(taken: ScalarBox[i64]) -> i64 {{ return taken.item; }} impl ScalarBox[T] {{ fn send(self) -> i64 {{ return take_box((self)); }} fn send_twice(self) -> i64 {{ let sent = take_box(self); return self.item; }} }}");
        let source = format!("{source} fn bad_point() -> i64 {{ let wrong = Point {{ x: false, y: 1 }}; return wrong.y; }}");
        let source = format!("{source} fn bad_fields() -> i64 {{ let extra = Point {{ z: 1 }}; return 0; }} fn dup_fields() -> i64 {{ let dup = Point {{ x: 1, x: false }}; return 0; }} fn missing_fields() -> i64 {{ let missing = Point {{ x: 1 }}; return 0; }}");
        let source = source.as_str();
        let source = format!("{source} enum CachedBox[T] {{ Item(T) }} fn pack(specialized_text: string) -> CachedBox[string] {{ return CachedBox[string]::Item(specialized_text); }}");
        let source = format!("{source} struct CachedRecord[T] {{ value: T, count: i64 }} fn record(record_text: string) -> CachedRecord[string] {{ return CachedRecord[string] {{ count: 2, value: record_text }}; }}");
        let source = format!("{source} fn relay(call_text: string) -> string {{ return generic_scalar[string](call_text); }}");
        let source = format!("{source} fn use_import() -> i64 {{ return imported_generic[i64](7); }}");
        let source = format!("{source} fn write_ptr(raw_param: *mut i64) -> i64 {{ unsafe {{ *raw_param = 7; }} return 0; }}");
        let source = format!("{source} fn read_ptr(read_param: *const i64) -> i64 {{ unsafe {{ return read_param.deref(); }} }}");
        let source = format!("{source} fn local_pointer() -> i64 {{ var pointee = 1; let local_ptr = &mut pointee as *mut i64; unsafe {{ *local_ptr = 7; return local_ptr.deref(); }} }}");
        let source = format!("{source} fn vector_sum(vector_arg: &vec[f64]) -> f64 {{ var total = 0.0; for item in vector_arg {{ total += item; }} return total; }}");
        let source = format!("{source} fn owned_loop() -> i64 {{ let empty_vec = vec[]; for unused in empty_vec {{ print(unused); }} return 0; }}");
        let source = format!("{source} fn moved_vec() -> i64 {{ spawn(|| -> i64 {{ return 0; }}); return 0; }}");
        let source = format!("{source} fn print_words(words: &vec[string]) -> i64 {{ for word in words {{ print(word); }} return 0; }}");
        let source = format!("{source} fn scan_words() -> i64 {{ let text_base = \"a b\"; let cursor = tokenize(text_base, \" \"); for token in cursor {{ print(token); }} return 0; }}");
        let source = format!("{source} fn local_words() -> i64 {{ let pieces = split(\"a,b\", \",\"); for piece in pieces {{ print(piece); }} return 0; }}");
        let source = format!("{source} enum Reading {{ Value(i64), Empty }} fn read_match(input: Reading) -> i64 {{ match input {{ Reading::Value(value) => {{ return value; }} Reading::Empty => {{ return 0; }} }} }}");
        let source = format!("{source} fn local_match() -> i64 {{ let reading = Reading::Value(42); match reading {{ Reading::Value(value) => {{ return value; }} Reading::Empty => {{ return 0; }} }} }}");
        let source = format!("{source} fn exits() -> i64 {{ exit(7); return 0; }} fn bad_exit() -> i64 {{ exit(false); return 0; }}");
        let source = format!("{source} enum Maybe {{ Some(i64), None }} fn step() -> Maybe {{ return Maybe::None; }} fn propagate() -> Maybe {{ step()?; return Maybe::Some(7); }} fn bind() -> Maybe {{ let value = step()?; return Maybe::Some(value); }}");
        let source = source.as_str();
        let tokens = Rc::new(ae_syntax::lex_diagnostic(source).unwrap());
        let mut functions = SharedFunctions::default();
        functions.insert("compute".into(), Signature {
            id: 9, params: vec![Type::Int(IntTy::I64)], ret: Type::Int(IntTy::I64), file: "case.ae".into(),
            public: false, extern_c: false,
        });
        functions.insert("consume_point".into(), Signature {
            id: 12, params: vec![Type::Struct(0)], ret: Type::Int(IntTy::I64), file: "case.ae".into(),
            public: false, extern_c: false,
        });
        functions.insert("imported_scalar".into(), Signature {
            id: 10, params: vec![Type::Int(IntTy::I64)], ret: Type::Int(IntTy::I64), file: "imported.ae".into(),
            public: true, extern_c: false,
        });
        functions.insert("imported_private".into(), Signature {
            id: 11, params: vec![Type::Int(IntTy::I64)], ret: Type::Int(IntTy::I64), file: "imported.ae".into(),
            public: false, extern_c: false,
        });
        let mut structs = vec![
            StructDef { name: "Point".into(), fields: vec![("x".into(), Type::Int(IntTy::I64)), ("y".into(), Type::Int(IntTy::I64))], file: "case.ae".into(), public: false, repr_c: false, is_copy: false, drop_fn: None, drop_returns_unit: false },
            StructDef { name: "Inner".into(), fields: vec![("x".into(), Type::Int(IntTy::I64))], file: "case.ae".into(), public: false, repr_c: false, is_copy: false, drop_fn: None, drop_returns_unit: false },
            StructDef { name: "Outer".into(), fields: vec![("inner".into(), Type::Struct(1)), ("tag".into(), Type::Int(IntTy::I64))], file: "case.ae".into(), public: false, repr_c: false, is_copy: false, drop_fn: None, drop_returns_unit: false },
            StructDef { name: "Holder".into(), fields: vec![("ready".into(), Type::Bool), ("text".into(), Type::String)], file: "case.ae".into(), public: false, repr_c: false, is_copy: false, drop_fn: None, drop_returns_unit: false },
            StructDef { name: "Guard".into(), fields: vec![("id".into(), Type::Int(IntTy::I64))], file: "case.ae".into(), public: false, repr_c: false, is_copy: false, drop_fn: Some(0), drop_returns_unit: false },
        ];
        let mut struct_names = HashMap::new();
        struct_names.insert("Point".into(), 0);
        struct_names.insert("Holder".into(), 3);
        struct_names.insert("Inner".into(), 1);
        struct_names.insert("Outer".into(), 2);
        struct_names.insert("Guard".into(), 4);
        let mut enums = vec![EnumDef {
            name: "Reading", variants: vec![("Value".into(), vec![Type::Int(IntTy::I64)]), ("Empty".into(), vec![])],
            file: "case.ae".into(), public: false, pattern: "Reading".into(), aliases: Vec::new(), is_copy: false,
        }];
        let mut enum_names = HashMap::new();
        enum_names.insert("Reading".into(), 0);
        enums.push(EnumDef {
            name: "Maybe", variants: vec![("Some".into(), vec![Type::Int(IntTy::I64)]), ("None".into(), vec![])],
            file: "case.ae".into(), public: false, pattern: "Maybe".into(), aliases: Vec::new(), is_copy: false,
        });
        enum_names.insert("Maybe".into(), 1);
        functions.insert("step".into(), Signature {
            id: 19, params: vec![], ret: Type::Enum("Maybe", 1), file: "case.ae".into(),
            public: false, extern_c: false,
        });
        let mut generics = Generics::default();
        let mut ctx = CompileContext::new();
        let mut parser = make_parser(
            "case.ae", source, tokens, &mut functions, &mut structs,
            &mut struct_names, &mut enums, &mut enum_names, &mut generics, &mut ctx,
        );
        let next_var = parser.bindings.next_var;
        let input = source.find("input: Reading").unwrap();
        parser.bindings.names.insert("input".into(), (89, false, Type::Enum("Reading", 0)));
        parser.bindings.binding_ranges.insert(89, input..input + "input".len());
        parser.seek_scalar_offset(source.find("{ match input").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved enum match").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Match(89, Type::Enum(_, 0), arms)]
            if matches!(arms[0].body.as_slice(), [Statement::Return(Expr::Variable(slot, Type::Int(IntTy::I64), ..), _)]
                if *slot == arms[0].bindings[0].0)));
        parser.bindings.names.remove("input");
        parser.bindings.binding_ranges.remove(&89);
        parser.seek_scalar_offset(source.find("{ exit(7)").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved exit").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Exit(Expr::Number(7), _), Statement::Return(..)]));
        parser.seek_scalar_offset(source.find("{ exit(false)").unwrap());
        let error = parser.lower_resolved_scalar_body().expect("resolved exit diagnostic").err().unwrap();
        assert_eq!(error.message, "exit expects an i64 status code");
        assert_eq!(*parser.current(), Kind::RParen);
        parser.sig.return_type = Type::Enum("Maybe", 1);
        parser.seek_scalar_offset(source.find("{ step()?").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved bare propagation").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Propagate(Expr::Call(19, _, Type::Enum(_, 1), _, _), Type::Enum(_, 1), _, None, _, _),
            Statement::Return(Expr::EnumLit(_, 1, 0, _), _)]));
        parser.seek_scalar_offset(source.find("{ let value = step").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved binding propagation").unwrap();
        let [Statement::Propagate(prop_value, prop_ty, prop_fields, prop_bound, _, _), Statement::Return(ret_expr, _)] = body.as_slice() else {
            panic!("unexpected binding-propagation body: {body:?}");
        };
        assert!(matches!(prop_value, Expr::Call(19, args, Type::Enum(_, 1), _, _) if args.is_empty()), "{prop_value:?}");
        assert_eq!(prop_ty, &Type::Enum("Maybe", 1));
        assert_eq!(prop_fields, &[Type::Int(IntTy::I64)]);
        let Some((payload_slot, payload_ty)) = prop_bound else {
            panic!("payload binding missing: {prop_bound:?}");
        };
        assert_eq!(payload_ty, &Type::Int(IntTy::I64));
        assert!(matches!(ret_expr, Expr::EnumLit(_, _, 0, vals)
            if matches!(&**vals, [Expr::Variable(vs, Type::Int(IntTy::I64), ..)] if vs == payload_slot)), "{ret_expr:?}");
        parser.sig.return_type = Type::Int(IntTy::I64);
        parser.seek_scalar_offset(source.find("{ let reading =").unwrap());
        let body = parser.lower_resolved_scalar_body().expect("resolved local enum match").unwrap();
        assert!(matches!(body.as_slice(), [Statement::Declare(slot, Expr::EnumLit(_, 0, 0, _)),
            Statement::Match(subject, Type::Enum(_, 0), arms), ..] if slot == subject && arms.len() == 2));
        parser.bindings.next_var = next_var;
    pointers_and_closures::run(&mut parser, source);
    control_and_shared::run(&mut parser, source);
}
