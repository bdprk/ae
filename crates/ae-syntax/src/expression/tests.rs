//! Unit tests for expression parsing.

use super::*;
use crate::Kind;

#[test]
fn token_entry_leaves_statement_boundaries_to_the_caller() {
    let source = "let value = fetch()?; return value;";
    let tokens = crate::lex_diagnostic(source).unwrap();
    let (initializer, end) = parse_expression_tokens("case.ae", source, &tokens, 3, true).unwrap();
    assert!(matches!(initializer.kind, ExpressionKind::Propagate(_)));
    assert_eq!(&source[initializer.range], "fetch()?");
    assert_eq!(tokens[end].kind, Kind::Semi);
    let (_, end_without_propagation) =
        parse_expression_tokens("case.ae", source, &tokens, 3, false).unwrap();
    assert_eq!(tokens[end_without_propagation].kind, Kind::Question);
    let (value, end) = parse_expression_tokens("case.ae", source, &tokens, end + 2, false).unwrap();
    assert_eq!(&source[value.range], "value");
    assert_eq!(tokens[end].kind, Kind::Semi);
}

#[test]
fn escaped_atoms_and_invalid_literals_preserve_source_ranges() {
    let source = r#" "a\n\"b" "#;
    let expression = parse_operator_expression("literal.ae", source).unwrap();
    assert_eq!(expression.range, 1..source.len() - 1);
    assert_eq!(expression.kind, ExpressionKind::Atom(Kind::Text(r#"a\n\"b"#.into())));

    let error = parse_operator_expression("literal.ae", r#" "a\n"#).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("E0003"));
    let span = error.primary.unwrap().span;
    assert_eq!(span.file.as_deref(), Some("literal.ae"));
    assert_eq!(span.range, 1..2);
}

#[test]
fn arrays_and_vectors_keep_element_order_and_ranges() {
    let source = "[1 + 2, item]";
    let array = parse_operator_expression("case.ae", source).unwrap();
    let ExpressionKind::Array(elements) = array.kind else {
        panic!("expected array");
    };
    assert_eq!(&source[elements[0].range.clone()], "1 + 2");
    assert_eq!(&source[elements[1].range.clone()], "item");

    let source = "vec[1.5, -2.5]";
    let vector = parse_operator_expression("case.ae", source).unwrap();
    assert_eq!(vector.range, 0..source.len());
    assert!(matches!(vector.kind, ExpressionKind::Vector(elements) if elements.len() == 2));
    assert!(matches!(parse_operator_expression("case.ae", "vec[]").unwrap().kind,
        ExpressionKind::Vector(elements) if elements.is_empty()));
    let error = parse_operator_expression("case.ae", "[]").unwrap_err();
    assert_eq!(error.primary.unwrap().span.range, 1..2);
}

#[test]
fn propagation_wraps_the_whole_statement_operand() {
    let source = "  maybe_find(flag)?";
    let expression = parse_operator_expression("case.ae", source).unwrap();
    assert_eq!(expression.range, 2..source.len());
    let ExpressionKind::Propagate(operand) = expression.kind else {
        panic!("expected a propagation marker");
    };
    assert!(matches!(operand.kind, ExpressionKind::Call { .. }));
    assert_eq!(&source[operand.range], "maybe_find(flag)");

    let error = parse_operator_expression("case.ae", "consume(maybe_find(flag)?)").unwrap_err();
    assert_eq!(error.primary.unwrap().span.range, 24..25);
    assert!(parse_operator_expression("case.ae", "maybe_find(flag)??").is_err());
}

#[test]
fn struct_initializers_preserve_field_order_and_nested_ranges() {
    let source = "Pair[i64, i64] { right: Point { x: 2 }, left: 1 + 3, }";
    let expression = parse_operator_expression("case.ae", source).unwrap();
    assert_eq!(expression.range, 0..source.len());
    let ExpressionKind::Struct { target, fields } = expression.kind else {
        panic!("expected struct literal");
    };
    assert!(matches!(target.kind, ExpressionKind::Specialization { .. }));
    assert_eq!(&source[fields[0].name_range.clone()], "right");
    assert_eq!(&source[fields[0].value.range.clone()], "Point { x: 2 }");
    assert_eq!(fields[1].name, "left");
    assert_eq!(&source[fields[1].value.range.clone()], "1 + 3");

    let error = parse_operator_expression("case.ae", "Point { x 2 }").unwrap_err();
    assert_eq!(error.primary.unwrap().span.range, 10..11);
}

#[test]
fn bracketed_call_targets_preserve_type_arguments_and_index_expressions() {
    let source = "make[Pair[i64, string], bool](7)";
    let parsed = parse_operator_expression("case.ae", source).unwrap();
    let ExpressionKind::Call { callee, .. } = parsed.kind else {
        panic!("expected a call");
    };
    let ExpressionKind::BracketedCallTarget { base, arguments } = callee.kind else {
        panic!("expected bracketed callee");
    };
    assert_eq!(&source[base.range], "make");
    assert_eq!(arguments.into_iter().map(|range| &source[range]).collect::<Vec<_>>(),
        ["Pair[i64, string]", "bool"]);

    for source in ["items[0](7)", "items[i + 1](7)"] {
        let parsed = parse_operator_expression("case.ae", source).unwrap();
        assert!(matches!(parsed.kind, ExpressionKind::Call { callee, .. }
            if matches!(callee.kind, ExpressionKind::Index { .. })));
    }
    let parsed = parse_operator_expression("case.ae", "items[i](7)").unwrap();
    assert!(matches!(parsed.kind, ExpressionKind::Call { callee, .. }
        if matches!(callee.kind, ExpressionKind::BracketedCallTarget { .. })));
}

#[test]
fn qualified_specializations_preserve_nested_type_arguments() {
    let source = "Outer[Inner[i64, string], bool]::Value";
    let parsed = parse_operator_expression("case.ae", source).unwrap();
    let ExpressionKind::Qualified { base, .. } = parsed.kind else {
        panic!("expected qualified name");
    };
    let ExpressionKind::Specialization { arguments, .. } = base.kind else {
        panic!("expected specialization");
    };
    let arguments: Vec<_> = arguments.into_iter().map(|range| &source[range]).collect();
    assert_eq!(arguments, ["Inner[i64, string]", "bool"]);
    assert!(matches!(parse_operator_expression("case.ae", "items[i]").unwrap().kind,
        ExpressionKind::Index { .. }));
    assert!(parse_operator_expression("case.ae", "Outer[]::Value").is_err());
}

#[test]
fn qualified_names_remain_distinct_from_field_access() {
    let source = "Result::Ok(value).field";
    let expression = parse_operator_expression("case.ae", source).unwrap();
    let ExpressionKind::Field { base, name } = expression.kind else {
        panic!("expected field access");
    };
    assert_eq!(name, "field");
    let ExpressionKind::Call { callee, arguments } = base.kind else {
        panic!("expected constructor call");
    };
    assert_eq!(arguments.len(), 1);
    let ExpressionKind::Qualified { base, name } = callee.kind else {
        panic!("expected qualified name");
    };
    assert_eq!(name, "Ok");
    assert_eq!(&source[base.range], "Result");

    let error = parse_operator_expression("case.ae", "Result::(value)").unwrap_err();
    assert_eq!(error, crate::pattern::parse_variant_pattern("case.ae", "Result::(value)").unwrap_err());
    assert_eq!(error.primary.unwrap().span.range, 8..9);
}

#[test]
fn address_casts_and_borrow_arguments_are_distinct() {
    let source = "call(&mut value as *mut i64, &other)";
    let parsed = parse_operator_expression("case.ae", source).unwrap();
    let ExpressionKind::Call { arguments, .. } = parsed.kind else {
        panic!("expected a call");
    };
    let ExpressionKind::AddressCast { binding, mutable, pointee, .. } = &arguments[0].kind else {
        panic!("expected an address conversion");
    };
    assert_eq!(binding, "value");
    assert!(*mutable);
    assert_eq!(&source[pointee.clone()], "i64");
    assert!(matches!(arguments[1].kind, ExpressionKind::BorrowArgument { mutable: false, .. }));
    assert!(parse_operator_expression("case.ae", "&value as *mut i64").is_err());
}

#[test]
fn sub_slice_ranges_split_at_the_top_level() {
    let source = "call(&v[1..3], &a[start..end], &w[i])";
    let tokens = crate::lex_diagnostic(source).unwrap();
    let parsed = parse_operator_expression("case.ae", source).unwrap();
    let ExpressionKind::Call { arguments, .. } = parsed.kind else {
        panic!("expected a call");
    };
    let bounds = |argument: &Expression| {
        let ExpressionKind::BorrowArgument { index, .. } = &argument.kind else {
            panic!("expected a borrow argument");
        };
        split_range_argument(&tokens, index.as_ref().unwrap())
    };
    // Closed bounds on a vector and on an array.
    let (start, end) = bounds(&arguments[0]).unwrap();
    assert_eq!(&source[start], "1");
    assert_eq!(&source[end], "3");
    let (start, end) = bounds(&arguments[1]).unwrap();
    assert_eq!(&source[start], "start");
    assert_eq!(&source[end], "end");
    // A single element index has no top-level `..`.
    assert!(bounds(&arguments[2]).is_none());
}

#[test]
fn pointer_cast_groups_before_method_call() {
    let source = "ptr as *mut Boxed[i64].deref()";
    let parsed = parse_operator_expression("case.ae", source).unwrap();
    let ExpressionKind::Call { callee, .. } = parsed.kind else {
        panic!("expected method call");
    };
    let ExpressionKind::Field { base, name } = callee.kind else {
        panic!("expected method name");
    };
    assert_eq!(name, "deref");
    let ExpressionKind::PointerCast { mutable, pointee, .. } = base.kind else {
        panic!("expected pointer conversion");
    };
    assert!(mutable);
    assert_eq!(&source[pointee], "Boxed[i64]");
    assert_eq!(&source[base.range], "ptr as *mut Boxed[i64]");
    assert!(parse_operator_expression("case.ae", "ptr as *const Boxed[Boxed[i64]").is_err());
}

#[test]
fn call_borrows_are_distinct_from_bitwise_and() {
    let source = "apply(&items, &mut point, x & y)";
    let parsed = parse_operator_expression("case.ae", source).unwrap();
    let ExpressionKind::Call { arguments, .. } = parsed.kind else {
        panic!("expected call");
    };
    for (argument, expected, expected_mutability) in [
        (&arguments[0], "items", false),
        (&arguments[1], "point", true),
    ] {
        let ExpressionKind::BorrowArgument { mutable, name, name_range, .. } = &argument.kind else {
            panic!("expected a borrowed argument");
        };
        assert_eq!(name, expected);
        assert_eq!(*mutable, expected_mutability);
        assert_eq!(&source[name_range.clone()], expected);
    }
    assert!(matches!(arguments[2].kind, ExpressionKind::Binary { operator: Kind::Amp, .. }));
    let error = parse_operator_expression("case.ae", "apply(&mut )").unwrap_err();
    assert_eq!(error.primary.unwrap().span.range, 11..12);
}

#[test]
fn postfix_binds_inside_prefix_and_before_multiplication() {
    let source = "-combine(values[0], point.x) * 3";
    let expression = parse_operator_expression("main.ae", source).unwrap();
    assert_eq!(expression.range, 0..source.len());
    let ExpressionKind::Binary { left, operator: Kind::Star, .. } = expression.kind else {
        panic!("expected multiplication");
    };
    let ExpressionKind::Prefix { operator: Kind::Minus, operand } = left.kind else {
        panic!("expected negation");
    };
    let ExpressionKind::Call { callee, arguments } = operand.kind else {
        panic!("expected call");
    };
    assert_eq!(callee.kind, ExpressionKind::Atom(Kind::Ident("combine".into())));
    assert_eq!(arguments.len(), 2);
    assert!(matches!(&arguments[0].kind, ExpressionKind::Index { .. }));
    assert!(matches!(&arguments[1].kind, ExpressionKind::Field { name, .. } if name == "x"));
    assert_eq!(&source[arguments[0].range.clone()], "values[0]");
    assert_eq!(&source[arguments[1].range.clone()], "point.x");

    let error = parse_operator_expression("main.ae", "combine(values[0)").unwrap_err();
    assert_eq!(error.primary.unwrap().span.range, 16..17);
}

#[test]
fn closure_literals_preserve_params_return_and_body_ranges() {
    let source = "|x: i64, y: string| -> i64 { return len(x); }";
    let expression = parse_operator_expression("case.ae", source).unwrap();
    assert_eq!(expression.range, 0..source.len());
    let ExpressionKind::Closure { params, return_type, body } = expression.kind else {
        panic!("expected a closure");
    };
    assert_eq!(params.len(), 2);
    assert_eq!(params[0].name, "x");
    assert_eq!(&source[params[0].name_range.clone()], "x");
    assert_eq!(&source[params[0].ty.clone()], "i64");
    assert_eq!(params[1].name, "y");
    assert_eq!(&source[params[1].ty.clone()], "string");
    assert_eq!(&source[return_type.clone()], "i64");
    assert_eq!(&source[body.clone()], "{ return len(x); }");

    // The empty-parameter shorthand, spaced as the run fixtures spell it.
    let source = "|| -> string { return \"hi\"; }";
    let expression = parse_operator_expression("case.ae", source).unwrap();
    assert_eq!(expression.range, 0..source.len());
    let ExpressionKind::Closure { params, return_type, body } = expression.kind else {
        panic!("expected a closure");
    };
    assert!(params.is_empty());
    assert_eq!(&source[return_type.clone()], "string");
    assert_eq!(&source[body.clone()], r#"{ return "hi"; }"#);

    // Function-type and borrowed parameter spellings ride the same
    // type-spelling capture as declarations.
    let source = "|f: fn(i64) -> i64, v: &vec[string]| -> i64 { return f(len(v)); }";
    let ExpressionKind::Closure { params, .. } =
        parse_operator_expression("case.ae", source).unwrap().kind
    else {
        panic!("expected a closure");
    };
    assert_eq!(&source[params[0].ty.clone()], "fn(i64) -> i64");
    assert_eq!(&source[params[1].ty.clone()], "&vec[string]");
}

#[test]
fn closure_headers_mis_spell_like_the_compiler_rejects_them() {
    // Missing arrow: both parsers take(Kind::Arrow) at the brace.
    let error = parse_operator_expression("case.ae", "|x: i64| { return x; }").unwrap_err();
    assert_eq!(error.message, "expected Arrow, found LBrace");
    assert_eq!(error.code.as_deref(), Some("E0010"));
    // A trailing comma demands another binding, at the closing pipe.
    let error = parse_operator_expression("case.ae", "|x: i64,| -> i64 { return 1; }").unwrap_err();
    assert_eq!(error.message, "expected identifier");
    // A parameter without its type: the colon is required.
    let error = parse_operator_expression("case.ae", "|x| -> i64 { return 1; }").unwrap_err();
    assert_eq!(error.message, "expected Colon, found Pipe");
    // The 17th parameter trips the shared limit text.
    let params = (0..17).map(|i| format!("p{i}: i64")).collect::<Vec<_>>().join(", ");
    let error = parse_operator_expression("case.ae",
        &format!("|{params}| -> i64 {{ return 1; }}")).unwrap_err();
    assert!(error.message.contains("closure parameter limit exceeded (16)"));
    // An unterminated body points at the end of the stream.
    let error = parse_operator_expression("case.ae", "|| -> i64 { return 1;").unwrap_err();
    assert!(error.message.contains("expected '}' to close the closure body"));
}

#[test]
fn self_forms_parse_as_plain_atoms() {
    // `Self` lexes as an identifier, so the impl forms ride the struct
    // literal and qualified-name paths without their own grammar.
    let source = "Self { x: 2 }";
    let expression = parse_operator_expression("case.ae", source).unwrap();
    assert_eq!(expression.range, 0..source.len());
    let ExpressionKind::Struct { target, fields } = expression.kind else {
        panic!("expected a struct literal");
    };
    assert_eq!(target.kind, ExpressionKind::Atom(Kind::Ident("Self".into())));
    assert_eq!(fields[0].name, "x");

    let source = "Self::Value(3)";
    let expression = parse_operator_expression("case.ae", source).unwrap();
    let ExpressionKind::Call { callee, .. } = expression.kind else {
        panic!("expected a constructor call");
    };
    let ExpressionKind::Qualified { base, name } = callee.kind else {
        panic!("expected a qualified name");
    };
    assert_eq!(name, "Value");
    assert_eq!(base.kind, ExpressionKind::Atom(Kind::Ident("Self".into())));
}

#[test]
fn malformed_and_deep_expressions_stop_at_a_source_boundary() {
    let error = parse_operator_expression("group.ae", "(2 * )").unwrap_err();
    assert_eq!(error.primary.unwrap().span.range, 5..6);

    let source = format!("{}2{}", "(".repeat(128), ")".repeat(128));
    let error = parse_operator_expression("group.ae", &source).unwrap_err();
    assert!(error.message.contains("complexity limit"));
    assert_eq!(error.primary.unwrap().span.range, 128..129);
}
