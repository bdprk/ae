use super::*;

#[test]
fn bounds_nested_blocks_and_else_if_chains() {
    for (allowed, excessive) in [
        (
            format!("{{ {}{} }}", "while true { ".repeat(64), "}".repeat(64)),
            format!("{{ {}{} }}", "while true { ".repeat(65), "}".repeat(65)),
        ),
        (
            format!("{{ if true {{}} {} }}", "else if true {} ".repeat(63)),
            format!("{{ if true {{}} {} }}", "else if true {} ".repeat(64)),
        ),
    ] {
        let allowed_tokens = crate::lex_diagnostic(&allowed).unwrap();
        assert!(parse_block("case.ae", &allowed, &allowed_tokens, 0).is_ok());
        let excessive_tokens = crate::lex_diagnostic(&excessive).unwrap();
        let error = parse_block("case.ae", &excessive, &excessive_tokens, 0).unwrap_err();
        assert_eq!(error.message, "statement nesting limit exceeded (64)");
    }
}

fn body(source: &str) -> Vec<Statement> {
    parse_body(&format!("{{ {source} }}"))
}

fn parse_body(source: &str) -> Vec<Statement> {
    let tokens = crate::lex_diagnostic(source).unwrap();
    let (body, end) = parse_block("case.ae", source, &tokens, 0).unwrap();
    assert_eq!(tokens[end].kind, Kind::Eof, "the block consumes its closing brace");
    body
}

#[test]
fn bindings_keep_mutability_names_and_ranges() {
    let source = "let name = fetch()?; var count = 0;";
    let wrapped = format!("{{ {source} }}");
    let statements = parse_body(&wrapped);
    assert_eq!(statements.len(), 2);
    let StatementKind::Binding { mutable, name, name_range, ty, initializer } = &statements[0].kind else {
        panic!("expected a binding");
    };
    assert!(!mutable);
    assert_eq!(name, "name");
    assert_eq!(&wrapped[name_range.clone()], "name");
    assert!(ty.is_none());
    assert_eq!(&wrapped[initializer.range.clone()], "fetch()?");
    assert!(matches!(initializer.kind, crate::expression::ExpressionKind::Propagate(_)));
    let StatementKind::Binding { mutable, name, .. } = &statements[1].kind else {
        panic!("expected a binding");
    };
    assert!(mutable);
    assert_eq!(name, "count");
}

#[test]
fn assignments_and_pointer_stores_are_distinct() {
    let source = "x = 1; y += 2; v[i] = 3; s.f = 4; *p = 5;";
    let statements = body(source);
    assert_eq!(statements.len(), 5);
    for (index, expected) in [Kind::Equal, Kind::PlusEqual, Kind::Equal, Kind::Equal].into_iter().enumerate() {
        let StatementKind::Assign { operator, .. } = &statements[index].kind else {
            panic!("statement {index} should be an assignment");
        };
        assert_eq!(*operator, expected);
    }
    assert!(matches!(statements[4].kind, StatementKind::PointerStore { .. }));
}

#[test]
fn calls_without_propagation_are_recorded_as_such() {
    let statements = body("helper(); save(x)?;");
    assert!(matches!(&statements[0].kind, StatementKind::Expr { propagates: false, .. }));
    assert!(matches!(&statements[1].kind, StatementKind::Expr { propagates: true, .. }));
}

#[test]
fn control_flow_shapes_nest_without_losing_ranges() {
    let source = "if a { let x = 1; } else if b { let y = 2; } else { let z = 3; }";
    let statements = body(source);
    let StatementKind::If { then_body, else_body, .. } = &statements[0].kind else {
        panic!("expected an if");
    };
    assert_eq!(then_body.len(), 1);
    let Some(ElseBranch::If(nested)) = else_body else {
        panic!("else-if must recurse, not nest a block");
    };
    let StatementKind::If { else_body: Some(ElseBranch::Block(inner)), .. } = &nested.kind else {
        panic!("the final else keeps a block");
    };
    assert_eq!(inner.len(), 1);
}

#[test]
fn loops_keep_the_range_and_container_forms_apart() {
    let statements = body("for i in 0..n { print(i); } for item in items { print(item); } while a { break; }");
    assert!(matches!(statements[0].kind, StatementKind::ForRange { .. }));
    assert!(matches!(statements[1].kind, StatementKind::ForIn { .. }));
    let StatementKind::While { body, .. } = &statements[2].kind else {
        panic!("expected a while");
    };
    assert!(matches!(body[0].kind, StatementKind::Break));
}

#[test]
fn match_arms_reuse_the_shared_pattern_grammar() {
    let source = "match shape { Shape::Rect(w, h) => { print(w); } Shape::Empty => { } }";
    let statements = body(source);
    let StatementKind::Match { arms, .. } = &statements[0].kind else {
        panic!("expected a match");
    };
    assert_eq!(arms.len(), 2);
    assert_eq!(arms[0].body.len(), 1);
    assert!(arms[1].body.is_empty());
}

#[test]
fn unsafe_blocks_and_print_assert_return_keep_their_values() {
    let statements = body("unsafe { *p = 1; } print(1); assert(true); return 2;");
    assert!(matches!(&statements[0].kind, StatementKind::Unsafe(inner) if inner.len() == 1));
    assert!(matches!(statements[1].kind, StatementKind::Print(_)));
    assert!(matches!(statements[2].kind, StatementKind::Assert(_)));
    assert!(matches!(statements[3].kind, StatementKind::Return(_)));
}

#[test]
fn visit_expressions_reaches_every_nested_statement() {
    let statements = body("if a { print(b); } else { return c; } while d { assert(e); }");
    let mut seen = 0;
    for statement in &statements {
        visit_expressions(statement, &mut |_| seen += 1);
    }
    assert_eq!(seen, 5, "if, print, return, while and assert each contribute one expression");
}

#[test]
fn a_statement_cannot_swallow_the_next_one() {
    let statements = body("let a = 1; let b = 2;");
    assert_eq!(statements.len(), 2);
    let source = "{ let a = ; }";
    let tokens = crate::lex_diagnostic(source).unwrap();
    let failure = parse_block("case.ae", source, &tokens, 0).unwrap_err();
    assert_eq!(failure.code.as_deref(), Some("E0011"));
    assert!(failure.message.contains("expected expression"));
}

#[test]
fn nested_blocks_and_calls_share_the_default_stack() {
    let source = format!(
        "{{ {} print({}1{}); {} }}",
        "if true {".repeat(63),
        "id(".repeat(63),
        ")".repeat(63),
        "}".repeat(63)
    );
    let tokens = crate::lex_diagnostic(&source).unwrap();
    parse_block("nested.ae", &source, &tokens, 0).unwrap();
}
