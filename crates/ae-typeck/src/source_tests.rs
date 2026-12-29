use super::*;
use ae_hir::lower_source;
use ae_ty::{IntTy, OrthoTyKind as T};

fn check(src: &str) -> Result<ThirProgram, String> {
    check_module(&lower_source("test.ae", src, Default::default())?)
}

#[test]
fn forward_calls_and_assignment() {
    let src = "fn main() { var x = add(1,2); x = x + 1; assert(x == 4); }\nfn add(a: i64, b: i64) -> i64 { return a+b; }";
    let p = check(src).unwrap();
    assert_eq!(p.bodies.len(), 2);
    let add = &p.bodies[1];
    assert_eq!(add.params.len(), 2);
    assert_eq!(p.ty_ctx.kind(add.ret_ty), T::Int(IntTy::I64));
    assert_eq!(add.body.span.line, 2);
    let ThirExprKind::Block { stmts, .. } = &p.bodies[0].body.kind else {
        panic!()
    };
    let ThirStmt::Let { local, init } = &stmts[0] else {
        panic!()
    };
    let ThirExprKind::Call { callee, args } = &init.kind else {
        panic!()
    };
    assert_eq!(callee.kind, ThirExprKind::Global(add.def));
    assert_eq!(args.len(), 2);
    assert_eq!(&src[init.span.range.clone()], "add(1,2)");
    assert!(
        matches!(&stmts[1],ThirStmt::Assign{place,..} if place.kind==ThirExprKind::Local(*local))
    );
}
#[test]
fn recursive_branches_and_scopes() {
    let p=check("fn sum(n: i64) -> i64 { if n == 0 { let x = 0; return x; } else { let x = n - 1; return n + sum(x); } }").unwrap();
    assert_eq!(p.ty_ctx.kind(p.bodies[0].body.ty), T::Never);
}
#[test]
fn checker_rejects_invalid_types() {
    use ae_hir::body::{Stmt, Value};
    // Start with resolved input to test the checker independently of any
    // overlapping diagnostics emitted by name resolution.
    let src = "fn f(n: i64) -> i64 { let x: i64 = n; assert(true); return f(x); }";
    let valid = lower_source("test.ae", src, Default::default()).unwrap();
    for (case, msg) in [
        "expected Bool",
        "missing return",
        "expected Bool",
        "wrong argument count",
        "expected Int",
        "expected Bool",
        "not mutable",
    ]
    .iter()
    .enumerate()
    {
        let mut module = valid.clone();
        let f = &mut module.functions[0];
        match case {
            0 => {
                f.result = "bool".into();
                let Stmt::Return(v) = &mut f.body[2] else {
                    panic!()
                };
                v.kind = Value::Int(1);
            }
            1 => {
                f.body.pop();
            }
            2 => {
                let Stmt::Assert(v) = &mut f.body[1] else {
                    panic!()
                };
                v.kind = Value::Int(1);
            }
            3 | 4 => {
                let Stmt::Return(v) = &mut f.body[2] else {
                    panic!()
                };
                let Value::Call(_, args) = &mut v.kind else {
                    panic!()
                };
                if case == 3 {
                    args.clear()
                } else {
                    args[0].kind = Value::Bool(false)
                }
            }
            5 => {
                let Stmt::Bind(_, _, t, _) = &mut f.body[0] else {
                    panic!()
                };
                *t = Some("bool".into())
            }
            _ => {
                let Stmt::Bind(_, _, _, init) = f.body[0].clone() else {
                    panic!()
                };
                f.body.insert(1, Stmt::Assign(init.clone(), None, init));
            }
        }
        let err = check_module(&module).unwrap_err();
        assert!(err.contains(msg), "{case}: {err}");
    }
}
#[test]
fn unsupported_statements_do_not_disappear() {
    assert!(
        check("fn main() { unsafe { print(1); } }")
            .unwrap_err()
            .contains("unsupported HIR statement")
    );
}

#[test]
fn concrete_instances_are_reused_across_calls() {
    let p = check(
        r#"
fn id[T](x: T) -> T {let y: T = x; return y;}
fn wrap[U](x: U) -> U {return id[U](x);}
fn main(){assert(id(true));assert(wrap[i64](9)==id[i64](9));assert(id(3)==3);}
"#,
    )
    .unwrap();
    let names: Vec<_> = p.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["main", "id[bool]", "wrap[i64]", "id[i64]"]);
    assert_eq!(p.ty_ctx.kind(p.bodies[1].ret_ty), T::Bool);
    assert_eq!(p.ty_ctx.kind(p.bodies[3].ret_ty), T::Int(IntTy::I64));
    assert_ne!(p.bodies[1].def, p.bodies[3].def);
}

#[test]
fn invalid_generic_calls_are_rejected() {
    for call in [
        "first(1,true)",
        "first[bool](1,2)",
        "first[i64,bool](1,2)",
        "first[Missing](1,2)",
    ] {
        let src = format!("fn first[T](a: T,b: T) -> T {{return a;}} fn main() {{print({call});}}");
        assert!(check(&src).is_err(), "accepted {call}");
    }
}
