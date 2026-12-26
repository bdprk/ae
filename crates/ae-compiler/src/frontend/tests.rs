use super::*;
use super::prelude::{result_generic_enum, specialize_result_variants};

// ADR-0235 slice 1: the generic vector constructor names its interned
// element type and maps onto the C family that currently carries it.
#[test]
fn generic_vector_constructor_names_and_c_families() {
    let mut ctx = CompileContext::new();
    let int = ctx.intern_vector_elem(Type::Int(IntTy::I64));
    let number = Type::Vector(int);
    assert_eq!(number.name(&ctx), "Vec[i64]");
    assert_eq!(c_families::c_type_field(number, &ctx), "ae_gvec");
    assert!(number.owned(), "a vector owns its storage");
    let text = ctx.intern_vector_elem(Type::String);
    assert_eq!(Type::Vector(text).name(&ctx), "Vec[string]");
    assert_eq!(c_families::c_type_field(Type::Vector(text), &ctx), "ae_strvec");
    let float = ctx.intern_vector_elem(Type::Float(FloatTy::F64));
    assert_eq!(c_families::c_type_field(Type::Vector(float), &ctx), "ae_gvec");
    let view = Type::VectorRef(text);
    assert_eq!(view.name(&ctx), "&Vec[string]");
    assert_eq!(c_families::c_type_field(view, &ctx), "const ae_strvec *");
    assert!(!view.owned(), "a borrow owns nothing");
    let bool_id = ctx.intern_vector_elem(Type::Bool);
    let bool_vec = Type::Vector(bool_id);
    assert_eq!(bool_vec.name(&ctx), "Vec[bool]");
    assert_eq!(c_families::vector_family(&ctx, bool_id), "ae_gvec");
    assert_eq!(bool_vec.c_temp(&ctx), "ae_gvec ");
}

// ADR-0235 slice 2: generic map and array constructors name their
// interned types and map onto the C families that currently carry them.
#[test]
fn generic_map_and_array_constructors_names_and_c_families() {
    let mut ctx = CompileContext::new();
    let m_int_id = ctx.intern_map_types(Type::String, Type::Int(IntTy::I64));
    let m_int = Type::MapOf(m_int_id);
    assert_eq!(m_int.name(&ctx), "Map[string, i64]");
    assert_eq!(c_families::map_family(&ctx, m_int_id), "ae_map");
    assert!(m_int.owned(), "a map owns its storage");
    let m_f64_id = ctx.intern_map_types(Type::String, Type::Float(FloatTy::F64));
    let m_f64 = Type::MapOf(m_f64_id);
    assert_eq!(m_f64.name(&ctx), "Map[string, f64]");
    assert_eq!(c_families::map_family(&ctx, m_f64_id), "ae_mapf");
    assert_eq!(ctx.find_map_types(Type::String, Type::Float(FloatTy::F64)), Some(m_f64_id));

    let arr_elem = ctx.intern_array_elem(Type::Int(IntTy::I64));
    let arr = Type::ArrayOf(arr_elem, 4);
    assert_eq!(arr.name(&ctx), "&[i64; 4]");
    assert!(!arr.owned(), "a borrowed array owns nothing");
    assert_eq!(ctx.find_array_elem(Type::Int(IntTy::I64)), Some(arr_elem));
}

// P2.4: every preset result family derives from the one generic Result
// declaration, and the two multi-value families name the prelude payload
// structs (ADR-0234). This pins the family order the C ids depend on.
#[test]
fn prelude_result_families_are_result_instantiations() {
    let (enums, names) = prelude_enums();
    let result = result_generic_enum();
    for (index, (alias, args)) in prelude_result_families().iter().enumerate() {
        assert_eq!(enums[index].name, *alias);
        assert_eq!(names[*alias], index);
        let variants = specialize_result_variants(&result, args);
        assert_eq!(enums[index].variants, variants);
        assert_eq!(variants[0].1, vec![args[0]]);
        assert_eq!(variants[1].1, vec![Type::String]);
        assert!(enums[index].aliases.contains(&"Result"));
    }
    assert_eq!(names["WriteResult"], names["IntResult"]);
    let structs = prelude_payload_structs();
    assert_eq!(structs[0].name, "FileInfo");
    assert_eq!(structs[1].name, "CommandOutput");
    assert!(matches!(prelude_result_families()[3].1[0], Type::Struct(0)));
    assert!(matches!(prelude_result_families()[6].1[0], Type::Struct(1)));
}

// The audit's P0.2 acceptance: two programs compiled one after the
// other must not answer from each other's registries. Function ids
// restart at 0 for every program, so a leaked `unsafe fn` at id 0
// would make the second program's safe function id 0 unsafe.
#[test]
fn compilation_registries_do_not_leak_between_programs() {
    // Program A: an `unsafe fn` at id 0 (E0704 wants the doc comment).
    let a = "/// Preconditions: v is a valid i64; single-threaded context.\nunsafe fn risky(v: i64) -> i64 { return v * 2; }\nfn main() { unsafe { print(risky(1)); } }";
    let (_, ctx_a) = compile_with_context(a).expect("program A compiles");
    assert!(ctx_a.is_unsafe_fn(0), "program A registers its unsafe fn at id 0");
    // Program B: id 0 is an ordinary safe function. Each compilation owns
    // its own CompileContext, so Program B starts from empty registries.
    let b = "fn safe(v: i64) -> i64 { return v + 1; }\nfn main() { print(safe(1)); }";
    let (_, ctx_b) = compile_with_context(b).expect("program B compiles");
    assert!(!ctx_b.is_unsafe_fn(0), "the unsafe marker leaked from program A");

    // Pointees: a program with an address cast fills the registry; the
    // next one starts from empty.
    let c = "fn main() { var v = 1; let raw = &mut v as *mut i64; print(2); }";
    let (_, ctx_c) = compile_with_context(c).expect("program C compiles");
    assert!(ctx_c.types.pointee_count() > 0, "the cast registered a pointee");
    let (_, ctx_plain) = compile_with_context("fn main() { print(3); }").expect("plain program compiles");
    assert_eq!(ctx_plain.types.pointee_count(), 0, "the pointee registry carried entries across programs");

    // Extern names: same rule for the C-symbol map.
    let d = "/// Preconditions: size is a positive byte count; the block is released once.\nextern \"C\" fn ae_std_alloc(size: i64, line: i64, column: i64) -> *mut i64;\nfn main() { unsafe { let _slot = ae_std_alloc(8, 1, 1); } print(1); }";
    let (_, ctx_d) = compile_with_context(d).expect("program D compiles");
    assert!(ctx_d.extern_name(0).is_some(), "the extern declaration registered");
    let (_, ctx_plain2) = compile_with_context("fn main() { print(4); }").expect("plain program 2 compiles");
    assert_eq!(ctx_plain2.extern_name(0), None, "an extern entry leaked from the previous program");
}

#[test] fn rejects_invalid_semantics() {
    for s in ["fn main() { let x = 1; x = 2; }", "fn main() { print(x); }", "fn main() { let x = x; }", "fn main() { var x = 1; let x = 2; }", "fn main() { print(9223372036854775808); }", "fn main() { print(1) }", "fn main() {} junk"] { assert!(compile(s).is_err(), "{s}"); }
}
#[test] fn rejects_type_errors() {
    for s in [
        "fn main() { if 1 { print(1); } }",
        "fn main() { while 1 { break; } }",
        "fn main() { print(true + 1); }",
        "fn main() { if true < false { print(1); } }",
        "fn main() { if 1 < true { print(1); } }",
        "fn main() { let x = 1; x = true; }",
        "fn main() { let b = true; b = 1; }",
        "fn main() { print(!1); }",
        "fn main() { print(-true); }",
        "fn main() { assert(1); }",
        "fn main() { let a = [\"hi\"]; }",
        "fn main() { let a = [1, true]; }",
        "fn main() { let x = 1 && true; }",
        "fn main() { if 1 == 1 && 2 { print(1); } }",
    ] { assert!(compile(s).is_err(), "{s}"); }
}
#[test] fn accepts_typed_programs() {
    for s in [
        "fn main() { let flag = true; if flag && !false { print(true); } }",
        "fn main() { print(true == true); print(false != true); }",
        "fn is_even(n: i64) -> bool { return n % 2 == 0; } fn main() { print(is_even(4) || is_even(3)); }",
        "fn pick(flag: bool, a: i64, b: i64) -> i64 { if flag { return a; } else { return b; } } fn main() { print(pick(1 < 2, 3, 4)); }",
        "fn main() { print(\"hello, 世界\"); print(true); print(1 < 2 && 2 < 3); assert(1 == 1); }",
    ] { assert!(compile(s).is_ok(), "{s}"); }
}
#[test] fn i8_u8_frontend_accepts_and_rejects_width_rules() {
    let parse_ok = |source: &str| -> Result<(), String> {
        let mut shared: SharedFunctions = HashMap::new();
        let mut structs: Vec<StructDef> = Vec::new();
        let mut struct_names: HashMap<String, usize> = HashMap::new();
        let (mut enums, mut enum_names) = prelude_enums();
        let mut generics = prelude_generics();
        let mut ctx = CompileContext::new();
        let mut next_id = 0usize;
        let functions = parse_source(
            "", source, &mut shared, &mut structs, &mut struct_names,
            &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
        ).map_err(|d| d.to_string())?;
        let program = Program { files: vec![functions], structs, enums, ctx };
        mir_pure::compile_program_pure_mir_bodies(&program)?;
        Ok(())
    };

    let valid = "
        struct Pair { a: i8, b: u8 }
        fn step(x: i8, y: u8) -> i8 {
            let n = -x;
            let s = n + (1 as i8);
            let b = (y & (15 as u8)) << (1 as u8);
            let ok = x < s && y >= b;
            let wide = s as i64;
            let flt = y as f64;
            let back_i = flt as i8;
            let back_u = wide as u8;
            let p = Pair { a: (-128) as i8, b: 255 as u8 };
            if ok { return back_i + (back_u as i8) + p.a; }
            return 127 as i8;
        }
        fn main() {
            let r = step(10 as i8, 20 as u8);
            print(r);
        }
    ";
    assert!(parse_ok(valid).is_ok(), "{:?}", parse_ok(valid));

    for bad in [
        "fn main() { let x = 128 as i8; }",
        "fn main() { let x = (-129) as i8; }",
        "fn main() { let x = 256 as u8; }",
        "fn main() { let x = (-1) as u8; }",
        "fn main() { let a = 1 as i8; let b = 2; let c = a + b; }",
        "fn main() { let a = 1 as i8; let b = 2 as u8; let c = a + b; }",
        "fn main() { let a = 1 as u8; let b = -a; }",
        "fn main() { let a = 1 as i8; let b = 2 as u8; let c = a < b; }",
    ] {
        assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
    }
}
#[test] fn all_int_widths_frontend_accepts_and_rejects_width_rules() {
    let parse_ok = |source: &str| -> Result<(), String> {
        let mut shared: SharedFunctions = HashMap::new();
        let mut structs: Vec<StructDef> = Vec::new();
        let mut struct_names: HashMap<String, usize> = HashMap::new();
        let (mut enums, mut enum_names) = prelude_enums();
        let mut generics = prelude_generics();
        let mut ctx = CompileContext::new();
        let mut next_id = 0usize;
        let functions = parse_source(
            "", source, &mut shared, &mut structs, &mut struct_names,
            &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
        ).map_err(|d| d.to_string())?;
        let program = Program { files: vec![functions], structs, enums, ctx };
        mir_pure::compile_program_pure_mir_bodies(&program)?;
        Ok(())
    };

    let valid = "
        struct AllInts {
            a: i16, b: i32, c: isize,
            d: u16, e: u32, f: u64, g: usize,
        }
        fn take_all(p: AllInts) -> usize {
            let x = -p.a + (1 as i16);
            let y = p.b << (1 as i32);
            let z = -p.c - (1 as isize);
            let u = p.d + (1 as u16);
            let v = p.e & (7 as u32);
            let w = p.f ^ (3 as u64);
            let s = p.g + (x as usize) + (y as usize) + (z as usize) + (u as usize) + (v as usize) + (w as usize);
            let f = s as f64;
            return f as usize;
        }
        fn main() {
            let p = AllInts {
                a: (-32768) as i16, b: 2147483647 as i32, c: (-1) as isize,
                d: 65535 as u16, e: 4294967295 as u32, f: 9223372036854775807 as u64, g: 0 as usize,
            };
            print(take_all(p));
        }
    ";
    assert!(parse_ok(valid).is_ok(), "{:?}", parse_ok(valid));

    for bad in [
        "fn main() { let x = 32768 as i16; }",
        "fn main() { let x = (-32769) as i16; }",
        "fn main() { let x = (-1) as u16; }",
        "fn main() { let x = 65536 as u16; }",
        "fn main() { let x = 2147483648 as i32; }",
        "fn main() { let x = (-2147483649) as i32; }",
        "fn main() { let x = (-1) as u32; }",
        "fn main() { let x = 4294967296 as u32; }",
        "fn main() { let x = (-1) as u64; }",
        "fn main() { let x = (-1) as usize; }",
        "fn main() { let a = 1 as isize; let b = 2; let c = a + b; }",
        "fn main() { let a = 1 as usize; let b = 2 as u64; let c = a + b; }",
        "fn main() { let a = 1 as u16; let b = -a; }",
        "fn main() { let a = 1 as u32; let b = -a; }",
        "fn main() { let a = 1 as u64; let b = -a; }",
        "fn main() { let a = 1 as usize; let b = -a; }",
    ] {
        assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
    }
}
#[test] fn wave3a_f32_char_unit_ptr_usize_frontend() {
    let parse_ok = |source: &str| -> Result<(), String> {
        let mut shared: SharedFunctions = HashMap::new();
        let mut structs: Vec<StructDef> = Vec::new();
        let mut struct_names: HashMap<String, usize> = HashMap::new();
        let (mut enums, mut enum_names) = prelude_enums();
        let mut generics = prelude_generics();
        let mut ctx = CompileContext::new();
        let mut next_id = 0usize;
        let functions = parse_source(
            "", source, &mut shared, &mut structs, &mut struct_names,
            &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
        ).map_err(|d| d.to_string())?;
        let program = Program { files: vec![functions], structs, enums, ctx };
        mir_pure::compile_program_pure_mir_bodies(&program)?;
        Ok(())
    };

    let valid = "
        fn side_effect(u: ()) {
            let c = 'a';
            let d = '\\u{4E2D}';
            if c < d { return; }
            return ();
        }
        fn take_f32(x: f32) -> f32 {
            let y = -x + (1.5 as f32);
            let z = (y as f64) as f32;
            let n = 10 as f32;
            return z * n;
        }
        fn main() {
            let u = ();
            side_effect(u);
            let f = take_f32(2.5 as f32);
            print(f);
            let c = (65 as u32) as char;
            let code = c as u32;
            print(c);
            print(code);
            var v = 42;
            unsafe {
                let p = &mut v as *mut i64;
                let addr = p as usize;
                let q = addr as *mut i64;
                *q = 99;
            }
            return;
        }
    ";
    assert!(parse_ok(valid).is_ok(), "{:?}", parse_ok(valid));

    for bad in [
        "fn main() { let a = 1.0 as f32; let b = a + 1.0; }",
        "fn main() { let a = 1.0 as f32; let b = a % (2.0 as f32); }",
        "fn main() { let c = 'a' + 'b'; }",
        "fn main() { let c = -'a'; }",
        "fn main() { let c = 'a' as i64; }",
        "fn main() { let c = 65 as char; }",
        "fn main() { let x = 1; let p = &x as *const i64; let a = p as usize; }",
        "fn main() { let a = 0 as usize; let p = a as *const i64; }",
    ] {
        assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
    }
}
#[test] fn wave3b_int_methods_frontend() {
    let parse_ok = |source: &str| -> Result<(), String> {
        let mut shared: SharedFunctions = HashMap::new();
        let mut structs: Vec<StructDef> = Vec::new();
        let mut struct_names: HashMap<String, usize> = HashMap::new();
        let (mut enums, mut enum_names) = prelude_enums();
        let mut generics = prelude_generics();
        let mut ctx = CompileContext::new();
        let mut next_id = 0usize;
        let functions = parse_source(
            "", source, &mut shared, &mut structs, &mut struct_names,
            &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
        ).map_err(|d| d.to_string())?;
        let program = Program { files: vec![functions], structs, enums, ctx };
        mir_pure::compile_program_pure_mir_bodies(&program)?;
        Ok(())
    };

    let valid = "
        fn add_checked(a: i8, b: i8) -> Option[i8] {
            let v = a.checked_add(b)?;
            return Option[i8]::Some(v);
        }
        fn main() {
            let a = 127 as i8;
            let w1 = a.wrapping_add(1 as i8);
            let w2 = ((-128) as i8).wrapping_neg();
            let s1 = a.saturating_add(10 as i8);
            let u = (5 as u8).saturating_sub(20 as u8);
            let wu = (1 as u64).wrapping_neg();
            let res = add_checked(a, 1 as i8);
            match res {
                Option::Some(v) => { print(v); }
                Option::None => { print(w1); print(w2); print(s1); print(u); print(wu); }
            }
        }
    ";
    assert!(parse_ok(valid).is_ok(), "{:?}", parse_ok(valid));

    for bad in [
        "fn main() { let x = (1 as i8).checked_add(1 as i64); }",
        "fn main() { let x = (1 as i8).wrapping_add(1 as u8); }",
        "fn main() { let x = (1 as i8).wrapping_add(); }",
        "fn main() { let x = (1 as u8).checked_neg(); }",
        "fn main() { let x = (1.0).wrapping_add(1.0); }",
        "fn main() { let x = true.wrapping_add(false); }",
    ] {
        assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
    }
}
#[test] fn p2_2_copy_semantics_frontend() {
    let parse_ok = |source: &str| -> Result<(), String> {
        let mut shared: SharedFunctions = HashMap::new();
        let mut structs: Vec<StructDef> = Vec::new();
        let mut struct_names: HashMap<String, usize> = HashMap::new();
        let (mut enums, mut enum_names) = prelude_enums();
        let mut generics = prelude_generics();
        let mut ctx = CompileContext::new();
        let mut next_id = 0usize;
        let functions = parse_source(
            "", source, &mut shared, &mut structs, &mut struct_names,
            &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id,
        ).map_err(|d| d.to_string())?;
        let program = Program { files: vec![functions], structs, enums, ctx };
        mir_pure::compile_program_pure_mir_bodies(&program)?;
        Ok(())
    };

    let valid = "
        #[derive(Copy)]
        struct Point { x: i64, y: i64 }

        #[repr(C)]
        #[derive(Copy)]
        struct Handle { fd: i32 }

        #[derive(Copy)]
        enum Tag { A(i64), B }

        #[derive(Copy)]
        struct Pair[A, B] { first: A, second: B }

        fn take_point(p: Point) -> i64 { return p.x + p.y; }
        fn dup[T: Copy](x: T) -> T { return x; }

        fn main() {
            let p = Point { x: 1, y: 2 };
            let p2 = p;
            let s1 = take_point(p);
            let s2 = take_point(p2);
            let p3 = dup[Point](p);
            let h = Handle { fd: 3 as i32 };
            let h2 = h;
            let t = Tag::A(10);
            let t2 = t;
            let pair = Pair[i8, u8] { first: 1 as i8, second: 2 as u8 };
            let pair2 = pair;
            let n = dup[i8](1 as i8);
            print(s1 + s2 + p2.x + (h2.fd as i64) + (n as i64));
            match t2 { Tag::A(v) => { print(v); } Tag::B => { print(0); } }
            print(pair2.first);
        }
    ";
    assert!(parse_ok(valid).is_ok(), "{:?}", parse_ok(valid));

    for bad in [
        "#[derive(Copy)]\nstruct Bad { s: string }\nfn main() {}",
        "#[derive(Copy)]\nenum Bad { S(string) }\nfn main() {}",
        "#[derive(Copy)]\nstruct DropCopy { x: i64 }\nimpl DropCopy { fn drop(&mut self) -> i64 { return 0; } }\nfn main() {}",
        "#[derive(Copy)]\nfn bad() {}\nfn main() {}",
        "#[derive(Copy)]\nstruct Pair[T] { v: T }\nfn main() { let p = Pair[string] { v: \"a\" }; }",
    ] {
        assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
    }
}
#[test] fn rejects_invalid_string_literals() {
    for s in ["fn main() { print(\"bad \\q\"); }", "fn main() { print(\"open }", "fn main() { print(\"\n\"); }"] { assert!(compile(s).is_err(), "{s}"); }
}
#[test] fn diagnostics_include_unicode_aware_position() {
    let e = compile("// 中文\nfn main() { print(@); }").unwrap_err();
    assert!(e.starts_with("2:19:"), "{e}");
}
#[test] fn malformed_inputs_do_not_panic() {
    // Deterministic corpus of arbitrary UTF-8 tokens and punctuation.
    let alphabet = ["a", "0", " ", "\n", "{", "}", "[", "]", "(", ")", ";", "+", "=", "/", "\"", "\\", "中", "🙂", "\0"];
    let mut state = 0x953c_16a7_4d82_13efu64;
    for _ in 0..5000 {
        let mut text = String::new();
        state ^= state << 13; state ^= state >> 7; state ^= state << 17;
        let len = (state as usize) % 150;
        for _ in 0..len {
            state ^= state << 13; state ^= state >> 7; state ^= state << 17;
            text.push_str(alphabet[(state as usize) % alphabet.len()]);
        }
        let result = std::panic::catch_unwind(|| compile(&text));
        assert!(result.is_ok(), "compiler panicked on {text:?}");
    }
}
#[test] fn token_positions_handle_unicode_and_newlines() {
    let tokens = lex("// 😀\nfn main() {\n print(1 + 2);\n}").unwrap();
    let plus = tokens.iter().find(|t| t.kind == Kind::Plus).unwrap();
    assert_eq!((plus.line, plus.column), (3, 10));
    let eof = tokens.last().unwrap();
    assert_eq!((eof.line, eof.column), (4, 2));
}
#[test] fn arithmetic_and_variables_compile() {
    assert!(compile("fn main() { let x = 2; var y = x + 3 * 4; y = y / 2; print(y); }").is_ok());
}

#[test]
fn capability_tables_match_the_real_operator_rules() {
    // ADR-40: a constraint whitelist must be a subset of the types that
    // actually support the operation, or the declaration would promise
    // something the per-instantiation type checker cannot deliver.
    let ctx = CompileContext::new();
    for &ty in AUDIT_TYPES {
        if Bound::Add.allows(ty, &[], &[]) { assert!(Capability::Add.supports(ty), "Add admits {}", ty.name(&ctx)); }
        if Bound::Ord.allows(ty, &[], &[]) { assert!(Capability::Ord.supports(ty), "Ord admits {}", ty.name(&ctx)); }
        if Bound::Eq.allows(ty, &[], &[]) { assert!(Capability::Eq.supports(ty), "Eq admits {}", ty.name(&ctx)); }
    }
}

#[test]
fn capability_audit_agrees_with_per_instantiation_checks() {
    // Differential test: with no constraint the audit steps aside and the
    // per-instantiation check decides. bool + bool must still fail while
    // i64, f64 and string pass.
    let body = "fn f[T](a: T, b: T) -> T { return a + b; }";
    for (ty, args, expected) in [
        ("i64", "1, 2", true), ("f64", "1.0, 2.0", true),
        ("string", "\"x\", \"y\"", true), ("bool", "true, false", false),
    ] {
        let source = format!("{body} fn main() {{ print(f[{ty}]({args})); }}");
        assert_eq!(compile(&source).is_ok(), expected, "{ty}: {source}");
    }
    // Copy still admits bool, so the declaration is rejected even when the
    // function is never instantiated: the error moves to the declaration.
    let weak = "fn f[T: Copy](a: T, b: T) -> T { return a + b; } fn main() { print(1); }";
    let err = compile(weak).unwrap_err();
    assert!(err.contains("declares T: Copy") && err.contains("bool"), "{err}");
    assert!(err.contains("1:5:"), "diagnostic must point at the constraint: {err}");
    // Narrowing the effective set to the supported types fixes it.
    assert!(compile("fn f[T: Add](a: T, b: T) -> T { return a + b; } fn main() { print(f[i64](1, 2)); }").is_ok());
    assert!(compile("fn f[T: Ord](a: T, b: T) -> T { return a + b; } fn main() { print(f[f64](1.0, 2.0)); }").is_ok());
}

#[test]
fn capability_audit_rejects_weak_constraints_without_false_positives() {
    for source in [
        "fn f[T: Add](a: T, b: T) -> T { return a - b; } fn main() { print(1); }",
        "fn f[T: Add](a: T, b: T) -> T { return a % b; } fn main() { print(1); }",
        "fn f[T: Eq](a: T, b: T) -> bool { return a && b; } fn main() { print(1); }",
        "fn f[T: Copy](a: T, b: T) -> bool { return a < b; } fn main() { print(1); }",
        "fn f[T: Copy](a: T, b: T) -> T { let y = a; return y + b; } fn main() { print(1); }",
    ] {
        assert!(compile(source).is_err(), "weak constraint accepted: {source}");
    }
    for source in [
        "fn f[T: Add](a: T, b: T) -> T { return a + b; } fn main() { print(f[i64](1, 2)); }",
        "fn f[T: Ord](a: T, b: T) -> T { let t = a + b; if t > a { return t; } return b; } fn main() { print(f[i64](1, 2)); }",
        "fn f[T: Eq](a: T, b: T) -> bool { return a == b; } fn main() { print(f[bool](true, false)); }",
        "fn f[T: Copy](a: T) -> T { return a; } fn main() { print(f[i64](1)); }",
        // An operator on a concrete-typed variable is never attributed to T.
        "fn f[T: Eq](a: T, n: i64) -> i64 { return n + 1; } fn main() { print(f[i64](1, 2)); }",
        // An unconstrained generic keeps ADR-33 behaviour.
        "fn f[T](a: T, b: T) -> T { return a + b; } fn main() { print(f[i64](1, 2)); }",
    ] {
        if let Err(err) = compile(source) { panic!("valid declaration rejected: {source}: {err}"); }
    }
}

#[test]
fn generic_declarations_share_one_token_buffer_per_file() {
    // ADR-41: before this change every declaration cloned the whole token
    // stream and source text, which is O(N^2) in the number of declarations.
    let mut shared = HashMap::new();
    let mut structs = Vec::new();
    let mut struct_names = HashMap::new();
    let (mut enums, mut enum_names) = prelude_enums();
    let mut generics = prelude_generics();
    let mut ctx = CompileContext::new();
    let mut next_id = 0usize;
    let source = "fn f[T: Add](a: T, b: T) -> T { return a + b; }\n\
fn g[U: Ord](a: U, b: U) -> U { return a + b; }\n\
fn h[V: Eq](a: V, b: V) -> bool { return a == b; }\n\
fn main() { print(f[i64](1, 2)); print(g[i64](3, 4)); print(h[bool](true, true)); }";
    parse_source("", source, &mut shared, &mut structs, &mut struct_names,
        &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id).unwrap();
    assert_eq!(generics.fn_defs.len(), 3, "expected three generic declarations");
    let tokens = Rc::clone(&generics.fn_defs[0].tokens);
    let text = Rc::clone(&generics.fn_defs[0].source);
    for def in &generics.fn_defs[1..] {
        assert!(Rc::ptr_eq(&tokens, &def.tokens), "each declaration copied the token stream");
        assert!(Rc::ptr_eq(&text, &def.source), "each declaration copied the source text");
    }
    assert_eq!(&*text, source);
}
