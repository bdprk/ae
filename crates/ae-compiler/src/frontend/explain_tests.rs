use super::explain;
use std::collections::BTreeSet;

/// Every code the compiler or lexer assigns must have text to explain it.
/// The scan reads string literals shaped like a diagnostic code; a code that
/// exists only in a comment is ignored, a code assigned without an entry fails.
#[test]
fn every_assigned_code_has_an_explanation() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut pending = vec![root.join("src"), root.join("crates")];
    let mut codes = BTreeSet::new();
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() { pending.push(path); continue; }
            if path.extension().and_then(|ext| ext.to_str()) != Some("rs") { continue; }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let mut at = 0;
            while let Some(found) = text[at..].find("\"E") {
                let start = at + found + 1;
                let rest = &text[start..];
                let bytes = rest.as_bytes();
                if bytes.len() > 5
                    && bytes[1..5].iter().all(u8::is_ascii_digit)
                    && !bytes[5].is_ascii_digit()
                {
                    codes.insert(rest[..5].to_owned());
                }
                at = start;
            }
        }
    }
    assert!(codes.len() >= 10, "scan found too few codes: {codes:?}");
    for code in codes {
        assert!(explain(&code).is_some(), "no explanation registered for {code}");
    }
}

#[test]
fn p2_2_drop_trait_and_order_frontend() {
    use super::*;
    let parse_with_structs = |source: &str| -> Result<(Vec<Function>, Vec<StructDef>), String> {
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
        Ok((functions, structs))
    };

    // 1. `impl Drop for T` with omitted return (`-> ()`) sets `drop_returns_unit = true`.
    let (_, structs) = parse_with_structs("
        struct Guard { id: i64 }
        impl Drop for Guard {
            fn drop(&mut self) { print(self.id); }
        }
        fn main() {
            let a = Guard { id: 1 };
            let b = Guard { id: 2 };
        }
    ").expect("impl Drop with omitted return");
    assert!(structs[0].drop_fn.is_some());
    assert!(structs[0].drop_returns_unit);

    // 2. `impl Drop for T` with explicit `-> ()` sets `drop_returns_unit = true`.
    let (_, structs) = parse_with_structs("
        struct Guard { id: i64 }
        impl Drop for Guard {
            fn drop(&mut self) -> () { print(self.id); }
        }
        fn main() { let g = Guard { id: 1 }; }
    ").expect("impl Drop with -> ()");
    assert!(structs[0].drop_fn.is_some());
    assert!(structs[0].drop_returns_unit);

    // 3. Legacy `fn drop(&mut self) -> i64` keeps `drop_returns_unit = false`.
    let (_, structs) = parse_with_structs("
        struct Guard { id: i64 }
        impl Guard {
            fn drop(&mut self) -> i64 { print(self.id); return 0; }
        }
        fn main() { let g = Guard { id: 1 }; }
    ").expect("legacy drop -> i64");
    assert!(structs[0].drop_fn.is_some());
    assert!(!structs[0].drop_returns_unit);

    // 4. Reverse declaration order in `Statement::Frees` (later `b` freed before earlier `a`).
    let (functions, _) = parse_with_structs("
        struct Guard { id: i64 }
        impl Drop for Guard {
            fn drop(&mut self) { print(self.id); }
        }
        fn main() {
            let a = Guard { id: 1 };
            let b = Guard { id: 2 };
        }
    ").expect("reverse drop order");
    let main_fn = functions.iter().find(|f| f.id == 1).expect("main");
    let frees = main_fn.body.iter().find_map(|s| match s {
        Statement::Frees(items) => Some(items),
        _ => None,
    }).expect("main frees");
    assert_eq!(frees.len(), 2);
    assert!(frees[0].0 > frees[1].0, "expected reverse declaration order, got {frees:?}");

    // 5. Rejections.
    for bad in [
        "trait Drop { fn drop(&mut self); } fn main() {}",
        "#[derive(Copy)] struct C { x: i64 } impl Drop for C { fn drop(&mut self) {} } fn main() {}",
        "struct G { x: i64 } impl G { fn drop(&mut self) {} } impl Drop for G { fn drop(&mut self) {} } fn main() {}",
        "struct G { x: i64 } impl Drop for G { pub fn drop(&mut self) {} } fn main() {}",
        "struct G { x: i64 } impl Drop for G { fn drop(&mut self) {} } fn main() { var g = G { x: 1 }; g.drop(); }",
        "struct G { x: i64 } impl Drop for G { fn drop(&mut self) {} } fn main() { var g = G { x: 1 }; G::drop(&mut g); }",
    ] {
        assert!(parse_with_structs(bad).is_err(), "expected error for: {bad}");
    }
}

#[test]
fn p2_3_fn_ptrs_frontend() {
    use super::*;
    let parse_ok = |source: &str| -> Result<Vec<Function>, String> {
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
        for function in &functions {
            let mut mir_fn = mir::lower_function(function, &ctx);
            mir::optimize_function(&mut mir_fn);
            mir::elaborate_drops(&mut mir_fn);
            mir::validate(&mir_fn, &ctx)?;
        }
        Ok(functions)
    };

    let valid = "
        fn double(x: i64) -> i64 { return x * 2; }
        fn noop(x: i64) { print(x); }
        #[derive(Copy)]
        struct Holder { cb: fn(i64) -> i64, side: fn(i64) }
        struct Wrapper[T] { val: T }
        enum Action { Run(fn(i64) -> i64), None }
        fn pick(flag: bool) -> fn(i64) -> i64 {
            if flag { return double; }
            return |x: i64| -> i64 { return x + 10; };
        }
        fn higher() -> fn(i64) -> fn(i64) -> i64 {
            return pick_wrap;
        }
        fn pick_wrap(x: i64) -> fn(i64) -> i64 {
            return pick(x > 0);
        }
        fn main() {
            var f = double;
            let a = f(3);
            f = |x: i64| -> i64 { return x + 1; };
            let b = f(3);
            let h = Holder { cb: double, side: noop };
            let h2 = h;
            let c = h.cb(4);
            let d = (h2.cb)(5);
            (h.side)(a + b + c + d);
            let e = pick(false)(7);
            let w = Wrapper[fn(i64) -> i64] { val: double };
            let opt = Option[fn(i64) -> i64]::Some(double);
            let act = Action::Run(|x: i64| -> i64 { return x * 3; });
            print(e + w.val(2));
            match opt {
                Option::Some(g) => { print(g(1)); }
                Option::None => { print(0); }
            }
            match act {
                Action::Run(g) => { print(g(2)); }
                Action::None => { print(0); }
            }
        }
    ";
    parse_ok(valid).expect("valid fn ptr program");

    for bad in [
        "fn main() { let k = 1; let h = Holder { cb: |x: i64| -> i64 { return x + k; } }; } struct Holder { cb: fn(i64) -> i64 }",
        "unsafe fn risky(x: i64) -> i64 { return x; } fn main() { let f = risky; }",
        "fn takes_bool(b: bool) -> i64 { return 0; } struct Holder { cb: fn(i64) -> i64 } fn main() { let h = Holder { cb: takes_bool }; }",
        "fn bad(cb: fn(&string) -> &string) -> i64 { return 0; } fn main() {}",
    ] {
        assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
    }
}

#[test]
fn p2_3_first_class_closures_frontend() {
    use super::*;
    let parse_ok = |source: &str| -> Result<Vec<Function>, String> {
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
        for function in &functions {
            let mut mir_fn = mir::lower_function(function, &ctx);
            mir::optimize_function(&mut mir_fn);
            mir::elaborate_drops(&mut mir_fn);
            mir::validate(&mir_fn, &ctx)?;
        }
        Ok(functions)
    };

    let valid = "
        fn double(x: i64) -> i64 { return x * 2; }
        fn apply[F: Fn(i64) -> i64](f: F, x: i64) -> i64 { return f(x); }
        fn apply_copy[F: Fn(i64) -> i64 + Copy](f: F, x: i64) -> i64 { return f(x) + f(x); }
        fn run_mut[F: FnMut(i64) -> i64](var f: F, x: i64) -> i64 { return f(x); }
        fn run_once[F: FnOnce() -> string](f: F) -> string { return f(); }
        fn make_adder(base: i64) -> impl Fn(i64) -> i64 {
            return |x: i64| -> i64 { return x + base; };
        }
        fn main() {
            let offset = 10;
            let add_off = |x: i64| -> i64 { return x + offset; };
            print(apply(add_off, 5));
            print(apply(|x: i64| -> i64 { return x + offset; }, 7));
            print(apply(double, 3));
            print(apply_copy(add_off, 2));
            var total = 1;
            let inc = |x: i64| -> i64 { total = total + x; return total; };
            print(run_mut(inc, 4));
            let s = \"owned\";
            let take = || -> string { return s; };
            print(run_once(take));
            let s2 = \"borrowed\";
            print(apply(|x: i64| -> i64 { return len(s2) + x; }, 3));
            let adder = make_adder(20);
            print(adder(5));
            print(apply(adder, 6));
        }
    ";
    parse_ok(valid).expect("valid first-class closure program");

    for bad in [
        // Calling FnOnce parameter twice -> E0102
        "fn bad_once[F: FnOnce() -> i64](f: F) -> i64 { return f() + f(); } fn main() { let s = \"hi\"; print(bad_once(|| -> i64 { let t = s; return len(t); })); }",
        // Returning closure that borrows a &string parameter -> escaping borrow
        "fn bad_ret(s: &string) -> impl Fn() -> i64 { return || -> i64 { return len(s); }; } fn main() {}",
        // Mutating an immutable `let` capture -> rejected
        "fn main() { let x = 0; let f = || -> i64 { x = 1; return x; }; }",
    ] {
        assert!(parse_ok(bad).is_err(), "expected error for: {bad}");
    }
}
