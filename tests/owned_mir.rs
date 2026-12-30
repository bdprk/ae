use ae_compiler::{
    ae_codegen_c, ae_layout,
    ae_mir::{self, MirValue as V},
    compile_owned_source,
};

fn compile(src: &str) -> Vec<ae_mir::Body> {
    compile_owned_source("owned.ae", src, None).unwrap()
}
#[test]
fn recursion_across_backends() {
    let bodies = compile(
        "fn sum(n: i64) -> i64 { if n == 0 {return 0;} else {return n + sum(n - 1);} } fn answer() -> i64 {return sum(9);}",
    );
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(45, _))
    ));
    verify_backends(bodies, 45, "sum", true);
}

fn verify_backends(mut bodies: Vec<ae_mir::Body>, expected: i64, label: &str, wasm_enabled: bool) {
    bodies
        .iter_mut()
        .find(|b| b.name == "answer")
        .unwrap()
        .exposure = Some("answer".into());
    let conf = ae_codegen_c::EmitConfig {
        target: ae_layout::TargetSpec::host(),
        emit_main_wrapper: false,
    };
    let c = ae_codegen_c::emit_module_c(&bodies, &conf).unwrap();
    use std::{fs, process::Command};
    let dir = std::env::temp_dir().join(format!("ae-owned-{}-{label}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let src = dir.join("answer.c");
    let exe = dir.join(format!("answer{}", std::env::consts::EXE_SUFFIX));
    fs::write(
        &src,
        format!("{c}\nint main(void) {{return answer()=={expected} ? 0 : 1;}}\n"),
    )
    .unwrap();
    let cc = std::env::var_os("CC").unwrap_or_else(|| "gcc".into());
    let out = Command::new(cc)
        .arg("-std=c11")
        .arg(&src)
        .arg("-o")
        .arg(&exe)
        .arg("-lm")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(Command::new(&exe).status().unwrap().success());
    if wasm_enabled {
        let (bytes, _) = ae_codegen_wasm::emit_wasm_checked(&bodies).unwrap();
        assert!(bytes.starts_with(b"\0asm"));
        if Command::new("node").arg("--version").output().is_ok() {
            let wasm = dir.join("answer.wasm");
            fs::write(&wasm, bytes).unwrap();
            let js = "const m=new WebAssembly.Module(require('fs').readFileSync(process.argv[1])); const x=new WebAssembly.Instance(m).exports; if(x.answer()!==BigInt(process.argv[2])) process.exit(1);";
            assert!(
                Command::new("node")
                    .args(["-e", js])
                    .arg(&wasm)
                    .arg(expected.to_string())
                    .status()
                    .unwrap()
                    .success()
            );
            fs::remove_file(wasm).unwrap();
        }
    }
    fs::remove_file(exe).unwrap();
    fs::remove_file(src).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn branches_and_short_circuit() {
    let bodies = compile(
        "fn fail() -> bool {assert(false);return false;} fn test() -> i64 { var x = 3; if false && fail() { x = 5; } else { x = x + 7; } if true || fail() { return x; } return 0; }",
    );
    assert!(matches!(
        ae_mir::eval_module(&bodies, "test", &[]),
        Ok(V::Int(10, _))
    ));
    assert!(matches!(
        ae_mir::eval_module(&bodies, "fail", &[]),
        Err(ae_mir::MirEvalError::Spanned {line:1,column:27,source}) if matches!(*source,ae_mir::MirEvalError::AssertionFailed { .. })
    ));
}

#[test]
fn unit_entry_and_local_slots() {
    let bodies = compile(
        "fn main(){var n = 4; if n == 4 { let t = 17; n = t; } else { let t = 35; n = t; } assert(n == 17);}",
    );
    assert_eq!(ae_mir::eval_module(&bodies, "main", &[]).unwrap(), V::Unit);
}

#[test]
fn nested_loops_keep_separate_targets() {
    let bodies = compile(
        r#"
fn total() -> i64 {
    var n = 0;
    var sum = 0;
    while n < 5 {
        n += 1;
        if n == 2 { continue; }
        var j = 0;
        loop {
            j += 1;
            if j == 3 { break; }
            sum += n * j;
        }
    }
    return sum;
}
"#,
    );
    assert!(matches!(
        ae_mir::eval_module(&bodies, "total", &[]),
        Ok(V::Int(39, _))
    ));
}

#[test]
fn print_uses_the_runtime_host() {
    let bodies = compile(r#"fn main() { let s = "hello"; print(s); print(7 * 6); print(true); }"#);
    let mut host = ae_mir::BuiltinHost::new(vec![]);
    ae_mir::eval_module_with_host(&bodies, "main", &[], 1000, 20, &mut host).unwrap();
    assert_eq!(host.stdout_text(), "hello\n42\ntrue\n");
}

#[test]
fn strings_move_at_calls_but_print_only_reads() {
    let prefix = r#"fn pass(x: string) -> string { return x; } "#;
    let valid = format!(r#"{prefix}fn main() {{var x = "abc";print(x); x = pass(x);print(x);}}"#);
    let bodies = compile(&valid);
    let mut host = ae_mir::BuiltinHost::new(vec![]);
    ae_mir::eval_module_with_host(&bodies, "main", &[], 1000, 20, &mut host).unwrap();
    assert_eq!(host.stdout_text(), "abc\nabc\n");
    let invalid =
        format!(r#"{prefix}fn main() {{let x = "abc"; let y = pass(x);print(x);print(y);}}"#);
    let err = compile_owned_source("invalid.ae", &invalid, None).unwrap_err();
    assert!(err.contains("borrow check"), "{err}");
}

#[test]
fn recursive_generic_calls_preserve_concrete_signatures() {
    let bodies = compile(
        r#"
fn repeat[T](n: i64, x: T) -> T {
    if n == 0 {return x;}
    return repeat[T](n-1,x);
}
fn second[A,B](x: A,y: B) -> B {return y;}
fn answer() -> i64 {
    assert(repeat[bool](2,true));
    return second(false,repeat(3,42));
}
"#,
    );
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "generic", true);
}

#[test]
fn distinct_struct_instances_and_nested_fields() {
    let bodies = compile(
        r#"
struct Pair[T] { left: T, right: T }
struct Holder { pair: Pair[i64] }
fn right[T](pair: Pair[T]) -> T { return pair.right; }
fn answer() -> i64 {
    let nums = Pair[i64] { right: 42, left: 0 };
    let flags = Pair[bool] { left: false, right: true };
    let holder = Holder { pair: nums };
    assert(right(flags));
    return right(holder.pair);
}
"#,
    );
    assert_eq!(bodies[0].meta.struct_layouts.len(), 3);
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "record", true);
}

#[test]
fn malformed_records_do_not_reach_mir() {
    for src in [
        "struct P { n: i64 } fn main(){let p = P { n: false };}",
        "struct P { n: i64 } fn main(){let p = P { n: 1, n: 2 };}",
        "struct P { n: i64, a: bool } fn main(){let p = P { n: 1 };}",
        "struct P { n: P } fn main(){}",
        "struct P { n: i64 } fn main(){let p=P { n: 1 };print(p.unknown);}",
    ] {
        assert!(compile_owned_source("bad.ae", src, None).is_err(), "{src}");
    }
}

#[test]
fn recursive_aggregate_return_survives_frame_cleanup() {
    let bodies = compile(
        r#"
struct Point { x: i64, y: i64 }
fn shift(p: Point, n: i64) -> Point {
    if n == 0 { return p; }
    return shift(Point { x: p.x + 1, y: p.y + 2 }, n - 1);
}
fn answer() -> i64 {
    let a = shift(Point { x: 1, y: 2 }, 4);
    let b = shift(Point { x: 3, y: 4 }, 2);
    return a.x + a.y + b.x + b.y;
}
"#,
    );
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(28, _))
    ));
    verify_backends(bodies, 28, "recursive_record", true);
}

#[test]
fn nested_field_write_preserves_siblings() {
    let src = r#"
struct Pair { x: i64, y: i64 }
struct Holder { p: Pair }
fn answer() -> i64 {
    var h = Holder { p: Pair { x: 2, y: 20 } };
    h.p.x += h.p.y;
    return h.p.x + h.p.y;
}
"#;
    let bodies = compile(src);
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "nested_write", true);
    for bad in [
        src.replace("var h", "let h"),
        src.replace("+= h.p.y", "= true"),
    ] {
        assert!(compile_owned_source("bad.ae", &bad, None).is_err());
    }
}
#[test]
fn deep_inline_layouts_are_valid_but_generic_cycles_are_diagnosed() {
    let chain = |count: usize| {
        let mut src = String::new();
        for i in 0..count {
            src.push_str(&format!("struct S{i} {{ next: S{} }}\n", i + 1));
        }
        src.push_str(&format!("struct S{count} {{ n: i64 }} fn main() {{}}"));
        src
    };
    let src = chain(512);
    for program in [
        src.clone(),
        src.lines().rev().collect::<Vec<_>>().join("\n"),
    ] {
        assert_eq!(compile(&program)[0].meta.struct_layouts.len(), 513);
    }
    let mut generic = String::from("struct Layer0[T] { value: T }\n");
    for i in 1..=256 {
        generic.push_str(&format!(
            "struct Layer{i}[T] {{ value: Layer{}[T] }}\n",
            i - 1
        ));
    }
    generic.push_str("struct Root { layer: Layer256[i64] } fn main() {}");
    assert_eq!(compile(&generic)[0].meta.struct_layouts.len(), 258);
    for src in [
        "struct Node[T] { next: Node[Node[T]] } struct Root { n: Node[i64] } fn main() {}",
        "struct A { b: B } struct B { a: A } fn main() {}",
    ] {
        let err = compile_owned_source("layout.ae", &src, None).unwrap_err();
        assert!(err.contains("inline layout"), "{err}");
    }
}

#[test]
fn expression_budget_on_default_stack() {
    for expr in [
        format!("{}1", "1+".repeat(127)),
        format!("{}1", "- ".repeat(127)),
        format!("{}1{}", "(".repeat(127), ")".repeat(127)),
    ] {
        compile(&format!("fn answer() -> i64 {{return {expr};}}"));
    }
    let src = format!("fn answer() -> i64 {{return {}1;}}", "1+".repeat(128));
    assert!(
        compile_owned_source("deep.ae", &src, None)
            .unwrap_err()
            .contains("complexity limit")
    );
}

#[test]
fn diagnostic_expression_stack_boundary() {
    for expr in [
        format!("{}1", "1+".repeat(127)),
        format!("{}1", "- ".repeat(127)),
        format!("{}1{}", "(".repeat(127), ")".repeat(127)),
    ] {
        let src = format!("fn main() {{print({expr});}}");
        ae_compiler::frontend::check_source_diagnostic(&src).unwrap();
    }
}

#[test]
fn diagnostic_nested_call_boundary() {
    let src = format!(
        "fn id(x: i64) -> i64 {{return x;}} fn main() {{print({}1{});}}",
        "id(".repeat(63),
        ")".repeat(63)
    );
    ae_compiler::frontend::check_source_diagnostic(&src).unwrap();
}

#[test]
fn diagnostic_nested_block_boundary() {
    let src = format!(
        "fn main() {{ {} print(1); {} }}",
        "if true {".repeat(63),
        "}".repeat(63)
    );
    ae_compiler::frontend::check_source_diagnostic(&src).unwrap();
}

#[test]
fn diagnostic_combined_nesting_boundary() {
    let src = format!(
        "fn id(x: i64) -> i64 {{return x;}} fn main() {{ {} print({}1{}); {} }}",
        "if true {".repeat(63),
        "id(".repeat(63),
        ")".repeat(63),
        "}".repeat(63)
    );
    ae_compiler::frontend::check_source_diagnostic(&src).unwrap();
}

#[test]
fn diagnostic_nested_calls_check_arguments_in_order() {
    let prefix = "fn sum(a: i64, b: i64) -> i64 {return a+b;} fn main() {";
    for (expression, valid) in [
        ("sum(sum(1, 2), sum(3, sum(4, 5)))", true),
        ("sum(sum(1, false), 2)", false),
        ("sum(1, sum(2))", false),
        ("sum(sum(1, 2), 3, 4)", false),
    ] {
        let src = format!("{prefix} print({expression}); }}");
        assert_eq!(
            ae_compiler::frontend::check_source_diagnostic(&src).is_ok(),
            valid,
            "{src}"
        );
    }
}

#[test]
fn diagnostic_nested_block_expression_budget() {
    for expr in [
        format!("{}1", "1+".repeat(127)),
        format!("{}1", "- ".repeat(127)),
        format!("{}1{}", "(".repeat(127), ")".repeat(127)),
    ] {
        let src = format!(
            "fn main() {{ {} print({expr}); {} }}",
            "if true {".repeat(63),
            "}".repeat(63)
        );
        ae_compiler::frontend::check_source_diagnostic(&src).unwrap();
    }
}

#[test]
fn checked_array_reads_and_writes() {
    let src = "fn answer() -> i64 { var a = [1, 2, 9]; var i = 1; a[i] = a[0] + 29; return a[1] + a[2] + len(a); }";
    let bodies = compile(src);
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "arrays", true);
}

#[test]
fn indexed_update_evaluates_index_once() {
    let bodies = compile(
        "fn idx() -> i64 {print(7); return 1;} fn main() {var a = [1, 9]; a[idx()] += 3; print(a[1]);}",
    );
    let mut host = ae_mir::BuiltinHost::new(vec![]);
    ae_mir::eval_module_with_host(&bodies, "main", &[], 1000, 20, &mut host).unwrap();
    assert_eq!(host.stdout_text(), "7\n12\n");
}

#[test]
fn array_errors_are_checked_before_access() {
    for expr in ["a[-1]", "a[2]"] {
        let bodies = compile(&format!(
            "fn answer() -> i64 {{let a = [1, 2]; return {expr};}}"
        ));
        let err = ae_mir::eval_module(&bodies, "answer", &[]).unwrap_err();
        assert!(
            format!("{err:?}").contains("index out of bounds"),
            "{err:?}"
        );
    }
    for stmt in [
        "let a = [1, true];",
        "let a = [1]; a[0] = 2;",
        "var a = [1]; a[false] += 2;",
        "var a = [true]; a[0] += false;",
    ] {
        assert!(
            compile_owned_source("bad.ae", &format!("fn main() {{{stmt}}}"), None).is_err(),
            "{stmt}"
        );
    }
}

#[test]
fn static_array_length_preserves_element_effects() {
    let bodies = compile(
        "fn mark(n: i64) -> i64 {print(n); return n;} fn main() {print(len([mark(7), mark(8)]));}",
    );
    let mut host = ae_mir::BuiltinHost::new(vec![]);
    ae_mir::eval_module_with_host(&bodies, "main", &[], 1000, 20, &mut host).unwrap();
    assert_eq!(host.stdout_text(), "7\n8\n2\n");
}

#[test]
fn range_loop_snapshots_bounds_and_continue_advances() {
    let bodies = compile(
        r#"
fn answer() -> i64 {
    let a = [7, 20, 9, 26];
    var end = len(a);
    var total = 0;
    for i in 0..end {
        end = 0;
        if i == 1 { continue; }
        total += a[i];
    }
    for i in 2..1 { total += 100; }
    return total;
}
"#,
    );
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "range_array", true);
    for stmt in [
        "for i in 0..true {}",
        "for i in 0..3 {i += 1;}",
        "for i in 0..2 {} print(i);",
    ] {
        assert!(
            compile_owned_source("bad.ae", &format!("fn main() {{{stmt}}}"), None).is_err(),
            "{stmt}"
        );
    }
}

#[test]
fn owned_program_tracks_entry_after_pruning_and_shares_metadata() {
    let program = ae_compiler::compile_owned_program(
        "entry.ae",
        "fn unused() -> i64 { return 9; } fn main() { print(5); }",
        None,
    )
    .unwrap();
    assert_eq!(program.entry, Some(0));
    assert_eq!(program.bodies.len(), 1);
    assert_eq!(program.bodies[0].name, "main");
    assert!(std::sync::Arc::ptr_eq(
        &program.meta,
        &program.bodies[0].meta
    ));
    assert!(program.meta.intrinsics.values().any(|name| name == "print"));

    let library = ae_compiler::compile_owned_program(
        "lib.ae",
        "fn a() -> i64 { return 1; } fn b() -> i64 { return 2; }",
        None,
    )
    .unwrap();
    assert_eq!(library.entry, None);
    assert_eq!(library.bodies.len(), 2);
    for body in &library.bodies {
        assert!(std::sync::Arc::ptr_eq(&library.meta, &body.meta));
    }
}

#[test]
fn scalar_casts_use_shared_type_rules() {
    let bodies = compile(
        "fn convert(x: i64) -> i64 { return (((x as i32) as f64) as f32) as i64; } fn answer() -> i64 { return convert(42); }",
    );
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "casts", true);
    for expr in ["true as i64", "1 as bool", "\"x\" as i64", "1 as char"] {
        let src = format!("fn main() {{ let x = {expr}; }}");
        let error = compile_owned_source("cast.ae", &src, None).unwrap_err();
        assert!(error.contains("invalid scalar cast"), "{error}");
    }
}

#[test]
fn scalar_cast_range_checks_distinguish_literals_and_runtime_values() {
    for expr in ["128 as i8", "(-129) as i8", "256 as u8", "(-1) as u8"] {
        let src = format!("fn main() {{ let x = {expr}; }}");
        let error = compile_owned_source("cast.ae", &src, None).unwrap_err();
        assert!(error.contains("out of range"), "{error}");
    }
    compile("fn main() { let a = (-128) as i8; let b = 127 as i8; let c = 255 as u8; }");
    compile("fn narrow(n: i64) -> u8 { return n as u8; }");
}

#[test]
fn expected_types_flow_into_generic_calls_and_record_fields() {
    let declarations = r#"
struct Tag[T] { value: i64 }
struct Wrap { tag: Tag[i64] }
fn make[T](n: i64) -> Tag[T] { return Tag { value: n }; }
fn read(t: Tag[i64]) -> i64 { return t.value; }
fn forward() -> Tag[i64] { return make(8); }
fn identity[T](v: T) -> T { return v; }
fn choose[T](first: T, second: T) -> T { return second; }
"#;
    let src = format!(
        "{declarations}{}",
        r#"
fn answer() -> i64 {
    var a: Tag[i64] = make(1);
    a = make(2);
    let b = Wrap { tag: identity(make(12)) };
    let c = choose(forward(), make(8));
    return read(a) + read(make(20)) + read(c) + read(b.tag);
}
"#
    );
    let bodies = compile(&src);
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "context", false);
    for stmt in [
        "let x = make(0);",
        "let x: Tag[bool] = make[i64](1);",
        "let x: bool = len([1]);",
    ] {
        let invalid = format!("{declarations} fn main() {{ {stmt} }}");
        assert!(
            compile_owned_source("bad.ae", &invalid, None).is_err(),
            "{stmt}"
        );
    }
}

#[test]
fn package_generic_calls_across_backends() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!("ae-owned-package-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("identity.ae"),
        "pub fn identity[T](value: T) -> T { return value; }",
    )
    .unwrap();
    fs::write(
        dir.join("math.ae"),
        r#"use "identity.ae";
        pub fn twice(x: i64) -> i64 { return identity(x) + x; }"#,
    )
    .unwrap();
    let entry = dir.join("entry.ae");
    fs::write(
        &entry,
        r#"use "math.ae"; use "./identity.ae";
        fn answer() -> i64 { return twice(identity(21)); }"#,
    )
    .unwrap();
    let program =
        ae_compiler::compile_owned_path_with_imports(&entry, &ae_hir::PackageImports::new())
            .unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(matches!(
        ae_mir::eval_module(&program.bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(program.bodies, 42, "package", true);
}

#[test]
fn private_names_are_scoped_to_their_defining_module() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!("ae-private-defs-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    for (module, field, n) in [("left", "a", 17), ("right", "b", 25)] {
        fs::write(
            dir.join(format!("{module}.ae")),
            format!(
                r#"
            struct Item {{ {field}: i64 }}
            struct Boxed[T] {{ value: T }}
            fn unpack[T](item: Boxed[T]) -> T {{ return item.value; }}
            fn helper() -> i64 {{
                let item = Item {{ {field}: {n} }};
                let result = unpack(Boxed {{ value: item }});
                return result.{field};
            }}
            pub fn {module}() -> i64 {{ return helper(); }}
        "#
            ),
        )
        .unwrap();
    }
    let entry = dir.join("entry.ae");
    fs::write(
        &entry,
        r#"use "left.ae"; use "right.ae";
        fn answer() -> i64 { return left() + right(); }"#,
    )
    .unwrap();
    let program =
        ae_compiler::compile_owned_path_with_imports(&entry, &ae_hir::PackageImports::new())
            .unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(matches!(
        ae_mir::eval_module(&program.bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(program.bodies, 42, "private-defs", true);
}

#[test]
fn inherent_dispatch_uses_the_receiver_definition() {
    let bodies = compile(
        r#"
        struct Counter { n: i64 }
        impl Counter {
            fn start(n: i64) -> Self { return Self { n: n }; }
            fn advance(self, by: i64) -> Counter { return Self::start(self.n + by); }
            fn value(self) -> i64 { return self.n; }
        }
        struct Pair { a: i64, b: i64 }
        impl Pair { fn value(self) -> i64 { return self.a - self.b; } }
        fn value() -> i64 { return 1; }
        fn answer() -> i64 {
            let c = Counter::start(31).advance(4).advance(2);
            let p = Pair { a: 6, b: 2 };
            return c.value() + p.value() + value();
        }
    "#,
    );
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "inherent", true);
}

#[test]
fn inherent_calls_enforce_receiver_and_signature() {
    let prefix = "struct A { n: i64 } impl A { fn get(self) -> i64 { return self.n; } fn make(n: i64) -> A { return A { n: n }; } }";
    for expr in [
        "A::get()",
        "A::make(1).make(2)",
        "A::make(true)",
        "A::make(2).get(1)",
        "get()",
        "A::missing()",
    ] {
        let src = format!("{prefix} fn main() {{ let x = {expr}; }}");
        assert!(
            compile_owned_source("bad.ae", &src, None).is_err(),
            "{expr}"
        );
    }
    for (src, message) in [
        (
            "struct A { n: i64 } impl A { fn n(self) -> i64 { return 0; } }",
            "collides",
        ),
        ("struct A[T] { n: T } impl A {}", "parameter count"),
        (
            "struct A[T] { n: T } impl A[T] {} impl A[U] {}",
            "duplicate generic impl",
        ),
    ] {
        let err = compile_owned_source("bad.ae", src, None).unwrap_err();
        assert!(err.contains(message), "{err}");
    }
    for receiver in ["&self", "&mut self"] {
        let src = format!(
            "struct A {{ n: i64 }} impl A {{ fn read({receiver}) -> i64 {{ return self.n; }} }}"
        );
        compile(&src);
    }
    for src in [
        "struct A { n: i64 } impl A { fn bad(&self) { self.n = 1; } }",
        "struct A { n: i64 } impl A { fn set(&mut self) { self.n = 1; } } fn main() { let a = A { n: 0 }; a.set(); }",
        "struct A { n: i64 } impl A { fn set(&mut self) { self.n = 1; } fn bad(&self) { self.set(); } }",
    ] {
        assert!(compile_owned_source("bad.ae", src, None).is_err(), "{src}");
    }
}

#[test]
fn generic_methods_specialize_by_receiver_type() {
    let bodies = compile(
        r#"
        struct Wrap[T] { item: T }
        impl Wrap[U] {
            fn new(item: U) -> Self { return Self { item: item }; }
            fn replace(self, item: U) -> Self { return Self::new(item); }
            fn take(self) -> U { return self.item; }
        }
        fn answer() -> i64 {
            let flag = Wrap[bool]::new(false).replace(true);
            if flag.take() { return Wrap[i64]::new(1).replace(42).take(); }
            return 0;
        }
    "#,
    );
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "generic-method", true);
}

#[test]
fn imported_generic_method_resolves_private_helpers_at_definition() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!("ae-method-owner-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("lib.ae"),
        r#"
        pub struct Data[T] { item: T }
        fn helper() -> i64 { return 40; }
        impl Data[U] {
            fn new(item: U) -> Self { return Self { item: item }; }
            fn score(self, by: i64) -> i64 { return helper() + by; }
        }
    "#,
    )
    .unwrap();
    let entry = dir.join("entry.ae");
    fs::write(
        &entry,
        r#"use "lib.ae";
        fn helper() -> i64 { return 2; }
        fn answer() -> i64 { return Data[bool]::new(true).score(helper()); }"#,
    )
    .unwrap();
    let program =
        ae_compiler::compile_owned_path_with_imports(&entry, &ae_hir::PackageImports::new())
            .unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(matches!(
        ae_mir::eval_module(&program.bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(program.bodies, 42, "method-owner", true);
}

#[test]
fn static_trait_dispatch_uses_checked_signatures() {
    let bodies = compile(
        r#"
        trait Measure { fn score(self) -> i64; }
        struct Left { n: i64 }
        struct Right { n: i64 }
        impl Measure for Left { fn score(self) -> i64 { return self.n + 1; } }
        impl Measure for Right { fn score(self) -> i64 { return self.n * 2; } }
        fn read[X: Measure](x: X) -> i64 { return score(x); }
        fn answer() -> i64 {
            return read(Left { n: 11 }) + read[Right](Right { n: 10 }) + Left { n: 9 }.score();
        }
    "#,
    );
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "static-trait", true);
}

#[test]
fn trait_errors_are_rejected_before_codegen() {
    let prefix = "trait Score { fn get(x: T) -> i64; } struct A { n: i64 }";
    for (body, diagnostic) in [
        ("impl Score for A {}", "missing method"),
        (
            "impl Score for A { fn get(x: A) -> bool { return true; } }",
            "signature mismatch",
        ),
        (
            "impl Score for A { fn get(x: i64) -> i64 { return x; } }",
            "signature mismatch",
        ),
        (
            "impl Score for A { fn extra(x: A) -> i64 { return 1; } }",
            "has no method",
        ),
        (
            "impl Score for A { fn get(x: A) -> i64 { return 1; } } impl Score for A {}",
            "duplicate impl",
        ),
        (
            "fn read[X: Missing](x: X) -> i64 { return 1; }",
            "unknown trait",
        ),
        (
            "fn read[X: Score](x: X) -> i64 { return 1; } fn main() { print(read(1)); }",
            "does not implement",
        ),
    ] {
        let error = compile_owned_source("bad.ae", &format!("{prefix} {body}"), None).unwrap_err();
        assert!(error.contains(diagnostic), "{body}: {error}");
    }
}

#[test]
fn library_lowering_follows_private_calls_but_checks_user_modules_in_full() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!("ae-library-items-{}", std::process::id()));
    fs::create_dir_all(dir.join("std/core")).unwrap();
    fs::write(dir.join("ae.toml"), "").unwrap();
    let entry = dir.join("main.ae");
    let lib = dir.join("std/core/sample.ae");
    let user = dir.join("user.ae");
    fs::write(&entry, r#"use "user.ae"; fn main() { print(answer()); }"#).unwrap();
    fs::write(
        &user,
        r#"use "std/core/sample.ae"; pub fn answer() -> i64 { return outer(); }"#,
    )
    .unwrap();
    fs::write(
        &lib,
        "fn unused() -> i64 { return false; }
         fn inner() -> i64 { return 42; }
         pub fn outer() -> i64 { return inner(); }",
    )
    .unwrap();
    let compile =
        || ae_compiler::compile_owned_path_with_imports(&entry, &ae_hir::PackageImports::new());
    compile().unwrap();
    let original = fs::read_to_string(&lib).unwrap();
    fs::write(&lib, original.replace("return 42", "return false")).unwrap();
    let error = compile().err().unwrap();
    assert!(
        error.contains("sample.ae:2:") && error.contains("return type must be i64"),
        "{error}"
    );
    fs::write(&lib, original).unwrap();
    let source = fs::read_to_string(&user).unwrap();
    fs::write(&user, source + " fn uncalled() -> i64 { return false; }").unwrap();
    let error = compile().err().unwrap();
    assert!(
        error.contains("user.ae:1:") && error.contains("return type must be i64"),
        "{error}"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn standard_trait_and_receiver_fixtures_match_owned_interpreter_and_c() {
    verify_owned_fixtures(&[
        "cmp_traits",
        "bitwise_traits",
        "convert_traits",
        "clone_trait",
        "default_trait",
        "hash_trait",
        "num_traits",
        "display_trait",
        "compound_call_string",
        "pattern_matching_p25",
        "enum_generic_impls",
        "option_prelude",
        "result_propagation_non_string_error",
        "result_propagation_custom_error",
        "propagate_from",
        "result_error_chain",
        "result_specialized_expr",
        "preset_result_int_alias",
        "match_value_subject",
        "preset_result_unit_alias",
        "parse_f64",
        "borrow_move_after_last_use",
        "borrow_write_after_last_use",
        "borrow_mut_arg_after_last_use",
        "borrow_mut_call_after_last_use",
        "borrow_mut_call_read_before",
        "field_receiver_methods",
        "generic_impl",
    ]);
}

fn verify_owned_fixtures(names: &[&str]) {
    use std::{fs, path::Path};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/run");
    for &name in names {
        let source = root.join(format!("{name}.ae"));
        let expected = fs::read_to_string(source.with_extension("stdout"))
            .unwrap()
            .replace("\r\n", "\n");
        let program =
            ae_compiler::compile_owned_path_with_imports(&source, &ae_hir::PackageImports::new())
                .unwrap_or_else(|err| panic!("{name}: {err}"));
        verify_main_output(name, &program.bodies, &expected);
    }
}

fn verify_main_output(name: &str, bodies: &[ae_mir::Body], expected: &str) {
    use std::{fs, process::Command};
    let dir = std::env::temp_dir().join(format!("ae-owned-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let config = ae_codegen_c::EmitConfig {
        target: ae_layout::TargetSpec::host(),
        emit_main_wrapper: true,
    };
    let mut host = ae_mir::BuiltinHost::new(vec![]);
    ae_mir::eval_module_with_host(
        bodies,
        "main",
        &[],
        ae_mir::DEFAULT_STEP_LIMIT,
        ae_mir::DEFAULT_CALL_DEPTH_LIMIT,
        &mut host,
    )
    .unwrap_or_else(|err| panic!("{name}: {err:?}"));
    assert_eq!(host.stdout_text(), expected, "MIR {name}");
    let c =
        ae_codegen_c::emit_module_c(bodies, &config).unwrap_or_else(|err| panic!("{name}: {err}"));
    let path = dir.join(format!("{name}.c"));
    let exe = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    fs::write(&path, c).unwrap();
    let build = Command::new(std::env::var_os("CC").unwrap_or_else(|| "gcc".into()))
        .arg("-std=c11")
        .arg(path)
        .arg("-o")
        .arg(&exe)
        .arg("-lm")
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let output = Command::new(exe).output().unwrap();
    assert!(output.status.success(), "{name}: {output:?}");
    assert_eq!(
        String::from_utf8(output.stdout)
            .unwrap()
            .replace("\r\n", "\n"),
        expected,
        "C {name}"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn constrained_methods_select_the_named_trait() {
    let definitions = r#"
        trait First { fn score(self) -> i64; }
        trait Second { fn score(self) -> i64; }
        struct Data { n: i64 }
        impl First for Data { fn score(self) -> i64 { return self.n; } }
        impl Second for Data { fn score(self) -> i64 { return self.n * 2; } }
    "#;
    let bodies = compile(&format!(
        "{definitions} {}",
        r#"
        fn first[X: First](x: X) -> i64 { return x.score(); }
        fn second[Y: Second](y: Y) -> i64 { return score(y); }
        fn answer() -> i64 { return first(Data { n: 12 }) + second(Data { n: 15 }); }
    "#
    ));
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "bound-method", true);
    for body in [
        "fn main() { print(Data { n: 1 }.score()); }",
        "fn both[A: First, B: Second](a: A, b: B) -> i64 { return score(a); } fn main() { print(both(Data { n: 1 }, Data { n: 2 })); }",
    ] {
        let err = compile_owned_source("ambiguous.ae", &format!("{definitions} {body}"), None)
            .unwrap_err();
        assert!(err.contains("ambiguous trait method"), "{err}");
    }
}

#[test]
fn trait_impl_must_belong_to_the_trait_or_type_module() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!("ae-impl-owner-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("score.ae"),
        "pub trait Score { fn score(x: T) -> i64; }",
    )
    .unwrap();
    let data = dir.join("data.ae");
    let entry = dir.join("main.ae");
    let decl = "pub struct Data { n: i64 }";
    let implementation = "impl Score for Data { fn score(x: Data) -> i64 { return x.n; } }";
    let body = r#"use "score.ae"; use "data.ae";
        fn points[T: Score](value: T) -> i64 { return score(value); }
        fn answer() -> i64 { return points(Data { n: 42 }); }"#;
    let compile =
        || ae_compiler::compile_owned_path_with_imports(&entry, &ae_hir::PackageImports::new());
    fs::write(&data, decl).unwrap();
    fs::write(&entry, format!("{body} {implementation}")).unwrap();
    assert!(
        compile()
            .err()
            .unwrap()
            .contains("impl must live with trait")
    );
    fs::write(&entry, body).unwrap();
    fs::write(&data, format!("use \"score.ae\"; {decl} {implementation}")).unwrap();
    let program = compile().unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(matches!(
        ae_mir::eval_module(&program.bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
}

#[test]
fn owned_vectors_infer_elements_and_preserve_reads() {
    let bodies = compile(
        r#"
        fn values() -> Vec[i64] { return vec[3, 7, 11]; }
        fn main() {
            let empty: Vec[i64] = vec[];
            print(len(empty));
            let data = values();
            print(data[1]);
            print(data[0] + data[2]);
            print(len(data));
            let nested: Vec[Vec[i64]] = vec[vec[], vec[1]];
            print(len(nested));
        }
    "#,
    );
    verify_main_output("vectors", &bodies, "0\n7\n14\n3\n2\n");
}

#[test]
fn owned_vectors_push_borrows_the_target_and_moves_the_value() {
    let bodies = compile(
        r#"
        fn main() {
            var data: Vec[i64] = vec[];
            push(data, 4);
            push(data, data[0] + 3);
            print(data[1]);
            var names: Vec[string] = vec[];
            let name = "owned" + "!";
            push(names, name);
            print(len(names));
        }
    "#,
    );
    verify_main_output("vector_push", &bodies, "7\n1\n");
    for source in [
        "let a = vec[1]; push(a, 2);",
        "var a = vec[1]; push(a, false);",
        r#"var a: Vec[string] = vec[]; let s = "a" + "b"; push(a, s); print(s);"#,
    ] {
        let src = format!("fn main() {{ {source} }}");
        assert!(
            compile_owned_source("bad.ae", &src, None).is_err(),
            "{source}"
        );
    }
}

#[test]
fn owned_vectors_shared_parameters_preserve_the_caller() {
    let bodies = compile(
        r#"
        fn total(data: &Vec[i64]) -> i64 {
            var sum = 0;
            var i = 0;
            while i < len(data) {
                sum += data[i];
                i += 1;
            }
            return sum;
        }
        fn main() {
            var data = vec[2, 3];
            print(total(&data));
            push(data, 7);
            print(total(&data));
        }
    "#,
    );
    verify_main_output("vector_borrow", &bodies, "5\n12\n");
    let bad = "fn mutate(v: &Vec[i64]) { push(v, 3); }";
    assert!(compile_owned_source("bad.ae", bad, None).is_err());
}

#[test]
fn owned_vectors_borrow_indexed_elements_and_keep_their_owner_live() {
    let bodies = compile(
        r#"
        fn size[T](items: &Vec[T]) -> i64 { return len(items); }
        fn main() {
            let data = split("blue:red", ":");
            print(data[1]);
            print(size(&data));
            let rows = lines("a\nb\n");
            print(rows[0]);
            let raw = bytes("Hi");
            print(raw[1]);
            let nested = vec[vec[5, 7], vec[4]];
            print(nested[0][1]);
        }
    "#,
    );
    verify_main_output("vector_views", &bodies, "red\n2\na\n105\n7\n");
    let src = r#"fn main() {
        var data = vec["abc"];
        let part = data[0];
        push(data, "next");
        print(part);
    }"#;
    let err = compile_owned_source("bad.ae", src, None).unwrap_err();
    assert!(err.contains("borrow check"), "{err}");
}

#[test]
fn owned_vectors_default_to_i64_and_copy_string_views() {
    let bodies = compile(
        r#"
        struct Item { value: i64 }
        fn main() {
            var values = vec[];
            push(values, 42);
            print(values[0]);
            let text = "abcdef";
            let part = slice_view(text, 1, 4);
            var words = vec[part];
            push(words, part);
            print(words[1]);
            let rows = vec[vec[Item { value: 17 }]];
            print(rows[0][0].value);
        }
    "#,
    );
    verify_main_output("vector_defaults", &bodies, "42\nbcd\n17\n");
}

#[test]
fn owned_vectors_edit_in_place_and_discard_removed_values() {
    let bodies = compile(
        r#"
        struct Bag { items: Vec[string] }
        fn main() {
            var numbers = vec[1, 3];
            insert(numbers, 1, 2);
            insert(numbers, len(numbers), 4);
            remove_at(numbers, 0);
            pop(numbers);
            print(numbers[0]);
            print(numbers[1]);
            var bag = Bag { items: vec["head", "tail"] };
            let middle = "mid" + "dle";
            insert(bag.items, 1, middle);
            remove_at(bag.items, 0);
            pop(bag.items);
            print(bag.items[0]);
        }
    "#,
    );
    verify_main_output("vector_edits", &bodies, "2\n3\nmiddle\n");
    for stmt in [
        "insert(a, true, 2);",
        "insert(a, 1, false);",
        "pop(a, 0);",
        "remove_at(a, false);",
        "let x = pop(a);",
    ] {
        let src = format!("fn main() {{ var a = vec[1]; {stmt} }}");
        assert!(
            compile_owned_source("bad.ae", &src, None).is_err(),
            "{stmt}"
        );
    }
}

#[test]
fn owned_vectors_store_after_checking_the_index() {
    let bodies = compile(
        r#"
        fn index() -> i64 { print("index"); return 1; }
        fn value() -> i64 { print("value"); return 3; }
        fn main() {
            var numbers = vec[5, 0, 4];
            numbers[index()] = value();
            sort(numbers);
            print(numbers[0]);
            reverse(numbers);
            print(numbers[0]);
            var words = vec["abc", "ef"];
            words[0] = words[1];
            print(words[0]);
            var rows = vec[vec[2, 3]];
            rows[0] = vec[42];
            print(rows[0][0]);
        }
    "#,
    );
    verify_main_output("vector_store", &bodies, "index\nvalue\n3\n5\nef\n42\n");
    let bad = compile(
        r#"
        fn value() -> i64 { print("unexpected"); return 0; }
        fn main() { var numbers = vec[1]; numbers[2] = value(); }
    "#,
    );
    let mut host = ae_mir::BuiltinHost::new(vec![]);
    let err = ae_mir::eval_module_with_host(&bad, "main", &[], 1000, 20, &mut host).unwrap_err();
    assert!(err.to_string().contains("out of bounds"), "{err}");
    assert_eq!(host.stdout_text(), "");
}

#[test]
fn owned_vectors_match_existing_fixtures() {
    verify_owned_fixtures(&[
        "vector_wrapper",
        "nested_vector_fields",
        "nested_vectors",
        "string_vector_literals",
    ]);
}

#[test]
fn owned_vectors_iteration_borrows_until_loop_exit() {
    let bodies = compile(
        r#"fn main() {
        var data = vec[1, 2, 3];
        for x in data {
            if x == 2 { continue; }
            print(x);
        }
        push(data, 4);
        print(len(data));
    }"#,
    );
    verify_main_output("vector_loop", &bodies, "1\n3\n4\n");
    let bad = "fn main() { var v = vec[1]; for x in v { push(v, x); } }";
    let err = compile_owned_source("bad.ae", bad, None).unwrap_err();
    assert!(err.contains("borrow check"), "{err}");
}

#[test]
fn owned_vectors_reject_inconsistent_elements_and_indices() {
    for expr in ["vec[1, true]", "vec[false, 2]", "vec[1][true]"] {
        let src = format!("fn main() {{ let bad = {expr}; }}");
        assert!(
            compile_owned_source("bad.ae", &src, None).is_err(),
            "{expr}"
        );
    }
}

#[test]
fn owned_text_paths_and_search_match_across_backends() {
    verify_owned_fixtures(&["write_stdout"]);
    let bodies = compile(
        r#"
        fn main() {
            let path = path_join("folder", "note.txt");
            print(path_name(path));
            print(path_parent(path));
            print(count_lines_with("abc\nxyz\nabc", "a"));
            match find(path, "note") {
                IntResult::Ok(n) => { print(n); }
                IntResult::Err(_) => { print("missing"); }
            }
            match find(path, "absent") {
                IntResult::Ok(_) => { print("unexpected"); }
                IntResult::Err(_) => { print("missing"); }
            }
        }
    "#,
    );
    verify_main_output("paths", &bodies, "note.txt\nfolder\n2\n7\nmissing\n");
}

#[test]
fn owned_text_file_results_match_across_backends() {
    let path = std::env::temp_dir().join(format!("ae-text-{}.txt", std::process::id()));
    let src = r#"
        fn main() {
            let p = "FILE_PATH";
            match try_write_file(p, "abc") {
                WriteResult::Ok(n) => { print(n); }
                WriteResult::Err(_) => { print("write error"); }
            }
            match try_append_file(p, "def") {
                WriteResult::Ok(n) => { print(n); }
                WriteResult::Err(_) => { print("append error"); }
            }
            assert(path_exists(p));
            assert(!path_is_dir(p));
            match try_read_file(p) {
                ReadResult::Ok(s) => { print(s); }
                ReadResult::Err(_) => { print("read error"); }
            }
        }
    "#
    .replace("FILE_PATH", &path.to_string_lossy().replace('\\', "/"));
    verify_main_output("files", &compile(&src), "3\n3\nabcdef\n");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn owned_text_builtins_read_strings_and_views_across_backends() {
    let bodies = compile(
        r#"
        fn main() {
            print(trim(" 　x　 "));
            let text = trim("  abc  ");
            let part = slice_view(text, 0, 2);
            assert(contains(text, part));
            assert(starts_with(text, "a"));
            assert(ends_with(text, "c"));
            print(replace(text, part, repeat("z", 2)));
            print(slice(text, 1, 3));
            print(utf8_len("é猫"));
            print(utf8_prefix("é猫!", 2));
            print(text);
        }
    "#,
    );
    verify_main_output("text_calls", &bodies, "　x　\nzzc\nbc\n2\né猫\nabc\n");
}

#[test]
fn owned_text_builtins_report_runtime_errors_without_panicking() {
    for (call, column, expected) in [
        (r#"repeat("a", 0 - 1)"#, 19, "negative repeat count"),
        (
            r#"repeat("ab", 9223372036854775807)"#,
            19,
            "string too long",
        ),
        (r#"len(split("abc", ""))"#, 23, "empty separator"),
        (r#"replace("abc", "", "x")"#, 19, "empty separator"),
        (
            r#"utf8_prefix("abc", 0 - 1)"#,
            19,
            "character index out of bounds",
        ),
    ] {
        let bodies = compile(&format!("fn main() {{ print({call}); }}"));
        let mut host = ae_mir::BuiltinHost::new(vec![]);
        let err =
            ae_mir::eval_module_with_host(&bodies, "main", &[], 1000, 20, &mut host).unwrap_err();
        assert_eq!(err.to_string(), format!("ae:1:{column}: {expected}"));
    }
}

#[test]
fn owned_text_builtins_check_argument_positions_and_respect_shadowing() {
    for (call, message) in [
        ("contains(1, 2)", "argument 1"),
        ("repeat(\"a\", true)", "argument 2"),
        ("slice(\"abc\", 0, false)", "argument 3"),
        ("replace(\"a\", \"b\")", "expects 3 arguments"),
    ] {
        let src = format!("fn main() {{ print({call}); }}");
        let err = compile_owned_source("text.ae", &src, None).unwrap_err();
        assert!(err.contains(message), "{err}");
    }
    let bodies =
        compile("fn trim(n: i64) -> i64 { return n; } fn answer() -> i64 { return trim(42); }");
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
}

#[test]
fn string_intrinsics_borrow_for_comparisons_and_move_for_concat() {
    let bodies = compile(
        r#"
        fn main() {
            let label = "v" + to_string(42);
            assert(label == "v42");
            assert(label != "v" + to_string(43));
            print(label);
            print(label + "!");
        }
    "#,
    );
    let mut host = ae_mir::BuiltinHost::new(vec![]);
    ae_mir::eval_module_with_host(&bodies, "main", &[], 1000, 20, &mut host).unwrap();
    assert_eq!(host.stdout_text(), "v42\nv42!\n");
    let err = compile_owned_source(
        "move.ae",
        r#"fn main() { let a = "x"; let b = a + "!"; print(a); print(b); }"#,
        None,
    )
    .unwrap_err();
    assert!(err.contains("borrow check"), "{err}");
}

#[test]
fn borrowed_trait_receiver_writes_through_generic_parameter() {
    let bodies = compile(
        r#"
        trait Step { fn tick(&mut self) -> i64; fn peek(&self) -> i64; }
        struct Counter { n: i64 }
        impl Step for Counter {
            fn tick(&mut self) -> i64 { self.n += 1; return self.n; }
            fn peek(&self) -> i64 { return self.n; }
        }
        fn bump[T: Step](x: &mut T) -> i64 {
            let result = x.tick();
            assert(result == x.peek());
            return result;
        }
        fn answer() -> i64 {
            var a = Counter { n: 40 };
            assert(bump(&mut a) == 41);
            return a.tick();
        }
    "#,
    );
    let result = ae_mir::eval_module(&bodies, "answer", &[]);
    assert!(matches!(result, Ok(V::Int(42, _))), "{result:?}");
    verify_backends(bodies, 42, "borrowed-trait", true);
}

#[test]
fn borrowed_structs_disallow_aliasing_and_moving_owned_fields() {
    for source in [
        "struct A { n: i64 } fn both(a: &mut A,b: &A) -> i64 { return b.n; } fn main() { var a = A { n: 1 }; print(both(&mut a, &a)); }",
        "struct A { n: string } impl A { fn steal(&self) -> string { return self.n; } }",
        "struct A { n: string } impl A { fn steal(&mut self) -> string { return self.n; } }",
    ] {
        assert!(
            compile_owned_source("bad.ae", source, None).is_err(),
            "{source}"
        );
    }
}

#[test]
fn reborrowed_nested_fields_keep_their_offsets() {
    let bodies = compile(
        r#"
        struct Cell { guard: i64, n: i64 }
        struct Pair { left: Cell, right: Cell }
        impl Cell {
            fn add(&mut self, by: i64) -> i64 { self.n += by; return self.n; }
            fn read(&self) -> i64 { return self.n; }
        }
        impl Pair {
            fn update(&mut self) -> i64 { return self.right.add(self.left.read()); }
        }
        fn answer() -> i64 {
            var pair = Pair {
                left: Cell { guard: 7, n: 2 },
                right: Cell { guard: 9, n: 40 }
            };
            assert(pair.update() == 42);
            assert(pair.left.guard == 7);
            assert(pair.left.n == 2);
            assert(pair.right.guard == 9);
            return pair.right.read();
        }
    "#,
    );
    let result = ae_mir::eval_module(&bodies, "answer", &[]);
    assert!(matches!(result, Ok(V::Int(42, _))), "{result:?}");
    verify_backends(bodies, 42, "reborrow-fields", true);
}

#[test]
fn string_views_protect_their_base_until_the_last_read() {
    use std::{fs, path::Path};
    for name in [
        "borrow_move_during_view",
        "borrow_write_during_view",
        "borrow_mut_arg_during_view",
        "borrow_mut_call_during_view",
        "borrow_mut_call_in_branch",
        "borrow_mut_call_in_loop",
        "borrow_mut_call_read_after_in_statement",
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/ui")
            .join(format!("{name}.ae"));
        let src = fs::read_to_string(path).unwrap();
        let error = compile_owned_source(name, &src, None).expect_err(name);
        assert!(error.contains("borrow check"), "{name}: {error}");
    }
    for body in [
        r#"let a = slice_view("temp", 0, 1);"#,
        r#"let a = slice_view(s + "!", 0, 1);"#,
        "var a = slice_view(s, 0, 1);",
        "let a = slice_view(s, true, 1);",
        "let a = slice_view(s, 0, 1); s = a;",
    ] {
        let src = format!(r#"fn main() {{ var s = "text"; {body} }}"#);
        assert!(
            compile_owned_source("invalid.ae", &src, None).is_err(),
            "{body}"
        );
    }
}

#[test]
fn string_views_copy_to_owned_values_and_keep_temporary_arguments_alive() {
    let bodies = compile(
        r#"
        fn copy_text(text: &string) -> string { return to_string(text); }
        fn main() {
            var text = "hello" + " world";
            let snapshot = copy_text(text);
            let view = slice_view(text, 0, 5);
            assert(len(view) == 5);
            assert(view == "hello");
            assert(view != text);
            let saved = to_string(view);
            assert(copy_text(to_string(42)) == "42");
            assert(len("é") == 2);
            assert(len(to_string(123)) == 3);
            print(text);
            text = "changed";
            print(saved);
            print(snapshot);
        }
    "#,
    );
    verify_main_output("string_views", &bodies, "hello world\nhello\nhello world\n");
}

#[test]
fn generic_enum_constructors_keep_distinct_layouts() {
    let bodies = compile(
        r#"
        enum Maybe[T] { Empty, Value(T) }
        impl Maybe[T] { fn empty() -> Self { return Self::Empty; } }
        enum Item { Pair(Maybe[i64], Maybe[string]), End }
        fn make(n:i64) -> Item { return Item::Pair(Maybe::Value(n), Maybe[string]::Value("abc")); }
        fn pair() -> Item { return make(42); }
        fn absent() -> Maybe[i64] { return Maybe::Empty; }
        fn main() {
            let a = pair();
            let b = Maybe::Value(123);
            let c = Maybe[string]::empty();
            let d = absent();
            let e = Item::End;
            print(42);
        }
    "#,
    );
    assert_eq!(bodies[0].meta.enum_layouts.len(), 3);
    let V::Enum {
        variant: 0, fields, ..
    } = ae_mir::eval_module(&bodies, "pair", &[]).unwrap()
    else {
        panic!("expected Item::Pair")
    };
    let [
        V::Enum {
            def_id: left,
            variant: 1,
            fields: a,
        },
        V::Enum {
            def_id: right,
            variant: 1,
            fields: b,
        },
    ] = fields.as_slice()
    else {
        panic!("expected two Maybe::Value payloads")
    };
    assert_ne!(left, right);
    assert!(matches!(a.as_slice(), [V::Int(42, _)]));
    assert!(matches!(b.as_slice(),[V::String(s)] if s=="abc"));
    assert!(
        matches!(ae_mir::eval_module(&bodies,"absent",&[]),Ok(V::Enum{variant:0,fields,..}) if fields.is_empty())
    );
    verify_main_output("generic_enum", &bodies, "42\n");
}

#[test]
fn invalid_enum_payloads_and_recursive_layouts_are_rejected() {
    for src in [
        "enum E { A(i64) } fn make() -> E { return E::A; }",
        "enum E { A(i64) } fn make() -> E { return E::A(true); }",
        "enum E { A(i64) } fn make() -> E { return E::A(1,2); }",
        "enum E { A } fn make() -> E { return E::A(1); }",
        "enum E[T] { A(T) } fn make() -> E[i64] { return E[string]::A(1); }",
        "enum E { A(S) } struct S { inner: E } fn main() {}",
        "enum E { A } fn main() { let e = E::A; let bad = &e; }",
    ] {
        assert!(compile_owned_source("enum.ae", src, None).is_err(), "{src}");
    }
}

#[test]
fn match_nested_product_covers_all_cases_and_joins() {
    let bodies = compile(
        r#"
        enum Bit { Off, On }
        enum Pair { Both(Bit, Bit) }
        fn score(p: Pair) -> i64 {
            var n = 0;
            match p {
                Pair::Both(Bit::Off, _) => { n = 10; }
                Pair::Both(Bit::On, Bit::Off) => { return 11; }
                Pair::Both(Bit::On, Bit::On) => { n = 21; }
            }
            return n;
        }
        fn answer() -> i64 {
            return score(Pair::Both(Bit::Off, Bit::On)) + score(Pair::Both(Bit::On, Bit::Off)) + score(Pair::Both(Bit::On, Bit::On));
        }
    "#,
    );
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "match_product", true);
}

#[test]
fn match_checks_nested_coverage_and_reachability() {
    let prefix = "enum Bit { Off, On } enum Pair { Both(Bit,Bit) } fn score(p: Pair) { match p {";
    for (arms, reason) in [
        (
            "Pair::Both(Bit::Off, _) => {} Pair::Both(_, Bit::Off) => {}",
            "not exhaustive",
        ),
        (
            "Pair::Both(Bit::Off, _) => {} Pair::Both(Bit::Off, Bit::On) => {} _ => {}",
            "unreachable match arm",
        ),
        (
            "Pair::Both(_, Bit::On) => {} Pair::Both(_, Bit::Off) => {} _ => {}",
            "unreachable match arm",
        ),
        ("_ => {} Pair::Both(_, _) => {}", "unreachable match arm"),
        ("Pair::Both(a, a) => {}", "duplicate variable"),
        ("Pair::Both(a) => {}", "invalid pattern payload"),
        ("Pair::Both(Pair::Both(_, _), _) => {}", "wrong enum"),
    ] {
        let source = format!("{prefix}{arms} }} }}");
        let error = compile_owned_source("match.ae", &source, None).unwrap_err();
        assert!(error.contains(reason), "{arms}: {error}");
    }
}

#[test]
fn match_value_subject_is_evaluated_once_and_payloads_borrow() {
    let bodies = compile(
        r#"
        struct Point { x: i64 }
        enum Data { Both(Point, string), Empty }
        fn make() -> Data { print(1); return Data::Both(Point { x: 42 }, "ok"); }
        fn main() {
            match make() {
                Data::Both(p, text) => { print(p.x); print(text); }
                Data::Empty => { print(0); }
            }
            print(2);
        }
    "#,
    );
    verify_main_output("match_value", &bodies, "1\n42\nok\n2\n");
}

#[test]
fn match_keeps_subject_borrowed_until_arm_exit() {
    for action in ["let moved = value;", "value = Data::Empty;"] {
        let source = format!(
            "enum Data {{ Some(string), Empty }} fn main() {{ var value = Data::Some(\"test\"); match value {{ Data::Some(text) => {{ {action} print(text); }} _ => {{}} }} }}"
        );
        let error = compile_owned_source("subject.ae", &source, None).unwrap_err();
        assert!(
            error.contains("borrowed match subject"),
            "{action}: {error}"
        );
    }
}

#[test]
fn match_nested_enum_payload_cannot_be_moved() {
    let src = r#"
        enum Child { Text(string) }
        enum Parent { Wrap(Child) }
        fn take(p: Parent) -> Child {
            match p { Parent::Wrap(inner) => { return inner; } }
        }
    "#;
    let err = compile_owned_source("payload.ae", src, None).unwrap_err();
    assert!(err.contains("borrow") || err.contains("move"), "{err}");
}

#[test]
fn match_scopes_release_bindings_and_allow_reuse() {
    let bodies = compile(
        r#"
        enum E { A(string), B(string) }
        fn main(){
            var e = E::A("first");
            match e {
                E::A(v) => { print(v); }
                E::B(v) => { print(v); }
            }
            e = E::B("second");
            match e {
                E::B(v) => { print(v); }
                _ => { print(0); }
            }
        }
    "#,
    );
    verify_main_output("match_reuse", &bodies, "first\nsecond\n");
}

#[test]
fn propagation_transfers_owned_payloads_and_runs_defer_in_order() {
    let bodies = compile(
        r#"
        enum Status { Ok(string), Err(string) }
        fn get(ok:bool) -> Status {
            if ok {return Status::Ok("o" + "k");}
            return Status::Err("bad" + " input");
        }
        fn check(ok:bool) -> Status {
            defer { print("outer"); }
            get(true)?;
            defer { print("inner"); }
            let value = get(ok)?;
            defer { print("success"); }
            return Status::Ok(value);
        }
        fn main(){
            match check(false) {
                Status::Ok(_) => { print("unexpected"); }
                Status::Err(e) => { print(e); }
            }
            match check(true) {
                Status::Ok(v) => { print(v); }
                Status::Err(_) => { print("unexpected"); }
            }
        }
    "#,
    );
    verify_main_output(
        "propagation_owned",
        &bodies,
        "inner\nouter\nbad input\nsuccess\ninner\nouter\nok\n",
    );
}

#[test]
fn propagation_rejects_bad_shapes_types_and_deferred_returns() {
    for (src, reason) in [
        (
            "fn f() -> i64 { let a = Option[i64]::Some(1)?; return 0; }",
            "option return type",
        ),
        (
            "fn f() -> Option[i64] { let a = 1?; return Option::Some(a); }",
            "option value",
        ),
        (
            "fn f() -> Option[i64] { let a = Option[bool]::Some(true)?; return Option::None; }",
            "incompatible propagation",
        ),
        (
            "fn f() -> Result[i64,bool] { let a = Result[i64,i64]::Err(1)?; return Result::Ok(a); }",
            "cannot convert propagated error",
        ),
        (
            "enum E { Ok, Err(string) } fn f() -> E { let a = E::Ok?; return E::Ok; }",
            "requires a value",
        ),
        (
            "fn f() -> Option[i64] { defer {let a = Option[i64]::Some(1)?;} return Option::None; }",
            "defer block",
        ),
    ] {
        let err = compile_owned_source("bad.ae", src, None).unwrap_err();
        assert!(err.contains(reason), "{src}: {err}");
    }
}

#[test]
fn propagation_uses_package_wide_prelude_definitions() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!("ae-owned-prelude-{}", std::process::id()));
    let library = dir.join("legacy");
    fs::create_dir_all(&library).unwrap();
    let mut packages = ae_hir::PackageImports::new();
    packages.insert_package(
        dir.canonicalize().unwrap(),
        Default::default(),
        ae_hir::Edition::E2027,
    );
    packages.insert_package(
        library.canonicalize().unwrap(),
        Default::default(),
        ae_hir::Edition::E2026,
    );
    fs::write(
        library.join("numbers.ae"),
        r#"
        pub fn parse(text:&string) -> IntResult { return parse_int(text); }
        pub fn fresh() -> WriteResult { return IntResult::Ok(2); }
    "#,
    )
    .unwrap();
    let entry = dir.join("main.ae");
    fs::write(
        &entry,
        r#"use "legacy/numbers.ae";
        fn total(s:string) -> Result[i64,string] {
            let n = parse(s)?;
            let m = fresh()?;
            return Result::Ok(n+m);
        }
        fn main(){
            match total("40") {
                Result::Ok(n) => { print(n); }
                Result::Err(e) => { print(e); }
            }
            match total("x") {
                Result::Ok(n) => { print(n); }
                Result::Err(e) => { print(e); }
            }
        }
    "#,
    )
    .unwrap();
    let program = ae_compiler::compile_owned_path_with_imports(&entry, &packages).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(program.bodies[0].meta.enum_layouts.len(), 1);
    verify_main_output(
        "package_prelude",
        &program.bodies,
        "42\nnot a base-10 integer\n",
    );
}

#[test]
fn propagation_explicit_edition_controls_compatibility_names() {
    let src = "fn parse(s:string)->IntResult {return parse_int(s);}";
    compile_owned_source("legacy.ae", src, Some("2026")).unwrap();
    let err = compile_owned_source("modern.ae", src, Some("2027")).unwrap_err();
    assert!(err.contains("IntResult"), "{err}");
    compile_owned_source(
        "modern.ae",
        "fn parse(s:string)->Result[i64,string] {return parse_int(s);}",
        Some("2027"),
    )
    .unwrap();
}

#[test]
fn propagation_option_early_exit_across_backends() {
    let bodies = compile(
        r#"
        fn pick(ok:bool)->Option[i64] {
            if ok { return Option::Some(40); }
            return Option::None;
        }
        fn add(ok:bool)->Option[i64] {
            let n=pick(ok)?;
            return Option::Some(n+1);
        }
        fn unwrap(ok:bool)->i64 {
            match add(ok) {
                Option::Some(n)=>{return n;}
                Option::None=>{return 1;}
            }
        }
        fn answer()->i64 {return unwrap(true)+unwrap(false);}
    "#,
    );
    assert!(matches!(
        ae_mir::eval_module(&bodies, "answer", &[]),
        Ok(V::Int(42, _))
    ));
    verify_backends(bodies, 42, "option_propagation", true);
}

#[test]
fn propagation_preset_checks_the_whole_instantiation() {
    let src = r#"fn main() {
        match IntResult::Ok(3) {
            FloatResult::Ok(n) => {print(n);}
            IntResult::Err(e) => {print(e);}
        }
    }"#;
    let err = compile_owned_source("alias.ae", src, None).unwrap_err();
    assert!(err.contains("wrong enum"), "{err}");
}

#[test]
fn parse_f64_rejects_partial_input_at_the_call_site() {
    let bodies = compile(include_str!("run/parse_f64_trap.ae"));
    let mut host = ae_mir::BuiltinHost::new(vec![]);
    let error =
        ae_mir::eval_module_with_host(&bodies, "main", &[], 1000, 32, &mut host).unwrap_err();
    assert!(
        matches!(&error,
        ae_mir::MirEvalError::Spanned {line:4,column:13,source}
            if matches!(source.as_ref(),ae_mir::MirEvalError::AssertionFailed { message,.. } if message=="invalid float literal")),
        "{error:?}"
    );
}
