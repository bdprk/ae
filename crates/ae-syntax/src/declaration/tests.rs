use super::*;

#[test]
fn trait_and_impl_ranges_follow_the_repository_examples() {
    let source = include_str!("../../../../examples/traits.ae");
    let declarations = parse_declarations("traits.ae", source).unwrap();
    assert!(matches!(declarations[0].kind, DeclarationKind::Trait { .. }));
    assert_eq!(declarations[0].name, "Area");
    let DeclarationKind::Impl {
        target: Some(target),
    } = &declarations[1].kind
    else {
        panic!("expected trait implementation");
    };
    assert_eq!(&source[target.clone()], "i64");
    assert!(source[declarations[1].body.clone().unwrap()].contains("return shape * shape;"));

    let source = include_str!("../../../../examples/generic_impl.ae");
    let declarations = parse_declarations("generic_impl.ae", source).unwrap();
    let implementation = declarations
        .iter()
        .find(|declaration| matches!(declaration.kind, DeclarationKind::Impl { target: None }))
        .unwrap();
    assert_eq!(implementation.name, "Pair");
    let parameters: Vec<_> = implementation
        .type_parameters
        .iter()
        .map(|parameter| parameter.name.as_str())
        .collect();
    assert_eq!(parameters, ["K", "V"]);
}

#[test]
fn reads_attributes_on_structs_and_foreign_definitions() {
    let source = r#"pub #[repr(C)] struct Point { x: i64 }
#[no_mangle] extern "C" fn identity(value: i64) -> i64 { return value; }"#;
    let declarations = parse_declarations("case.ae", source).unwrap();
    assert_eq!(declarations[0].attribute, Some(DeclarationAttribute::ReprC));
    assert_eq!(declarations[0].range.start, 0);
    assert_eq!(
        declarations[1].attribute,
        Some(DeclarationAttribute::NoMangle)
    );
    assert_eq!(
        declarations[1].range.start,
        source.find("#[no_mangle]").unwrap()
    );
    assert!(parse_declarations(
        "case.ae",
        r#"#[no_mangle] extern "C" fn identity(value: i64) -> i64;"#
    )
    .is_err());

    let broken = "fn broken(value: i64 { }\n".to_owned() + source;
    let recovered = recover_declarations("case.ae", &broken);
    assert_eq!(recovered.diagnostics.len(), 1);
    assert_eq!(
        recovered.declarations[0].attribute,
        Some(DeclarationAttribute::ReprC)
    );
}

#[test]
fn signature_retains_mutability_and_callable_and_borrowed_types() {
    let source = "fn apply(var value: i64, call: fn(i64, &string) -> i64, values: &[i64; 3]) -> i64 { return value; }";
    let declarations = parse_declarations("case.ae", source).unwrap();
    let DeclarationKind::Function { parameters, .. } = &declarations[0].kind else {
        panic!("expected function declaration");
    };
    assert!(parameters[0].mutable);
    assert_eq!(&source[parameters[0].name_range.clone()], "value");
    assert!(!parameters[1].mutable);
    assert_eq!(&source[parameters[1].ty.clone()], "fn(i64, &string) -> i64");
    assert_eq!(&source[parameters[2].ty.clone()], "&[i64; 3]");
}

#[test]
fn function_parameter_limit_points_to_the_first_extra_parameter() {
    let parameters: Vec<_> = (0..=MAX_FUNCTION_PARAMETERS)
        .map(|index| format!("arg{index}: i64"))
        .collect();
    let limit = MAX_FUNCTION_PARAMETERS;
    let valid = format!(
        "fn f({}) -> i64 {{ return 0; }}",
        parameters[..limit].join(", ")
    );
    assert!(parse_declarations("case.ae", &valid).is_ok());
    let invalid = format!("fn f({}) -> i64 {{ return 0; }}", parameters.join(", "));
    let error = parse_declarations("case.ae", &invalid).unwrap_err();
    assert_eq!(
        error.message,
        format!("function parameter limit exceeded ({limit})")
    );
    assert_eq!(
        &invalid[error.primary.unwrap().span.range],
        format!("arg{limit}")
    );
}

#[test]
fn function_return_annotations_follow_the_entry_point_rule() {
    let source = "fn helper() {} fn main() {}";
    let declarations = parse_declarations("case.ae", source).unwrap();
    assert_eq!(declarations.len(), 2);
    assert_eq!(declarations[0].name, "helper");
    assert!(matches!(
        declarations[0].kind,
        DeclarationKind::Function { returns: None, .. }
    ));
    assert_eq!(declarations[1].name, "main");

    for invalid in ["fn main() -> i64 {}", "fn main[T]() {}", "fn main(x: i64) {}"] {
        assert!(parse_declarations("case.ae", invalid).is_err(), "{invalid}");
    }
}

#[test]
fn extern_declarations_require_a_return_type_and_semicolon() {
    for (source, expected) in [
        (r#"extern "C" fn foreign();"#, "expected Arrow, found Semi"),
        (
            r#"extern "C" fn foreign() -> i64 {}"#,
            "expected Semi, found LBrace",
        ),
    ] {
        let error = parse_declarations("case.ae", source).unwrap_err();
        assert_eq!(error.message, expected);
        let range = error.primary.unwrap().span.range;
        assert!(matches!(&source[range], ";" | "{"));
    }
}

#[test]
fn reads_foreign_prototypes_and_unsafe_definitions() {
    let source = "extern \"C\" fn foreign(value: i64) -> i64; unsafe fn local() -> i64 { return 1; }";
    let declarations = parse_declarations("case.ae", source).unwrap();
    assert!(matches!(
        &declarations[0].kind,
        DeclarationKind::Function { abi: Some(abi), unsafe_fn: false, .. } if abi == "C"
    ));
    assert_eq!(declarations[0].body, None);
    assert_eq!(
        &source[declarations[0].range.clone()],
        "extern \"C\" fn foreign(value: i64) -> i64;"
    );
    assert!(matches!(
        &declarations[1].kind,
        DeclarationKind::Function {
            abi: None,
            unsafe_fn: true,
            ..
        }
    ));
    assert_eq!(
        &source[declarations[1].body.clone().unwrap()],
        "{ return 1; }"
    );
    assert!(parse_declarations(
        "case.ae",
        include_str!("../../../../tests/run/extern_c_call.ae")
    )
    .is_ok());
    assert!(parse_declarations(
        "case.ae",
        include_str!("../../../../tests/run/unsafe_fn_call.ae")
    )
    .is_ok());
}

#[test]
fn enum_payload_spellings_and_variant_boundaries_are_preserved() {
    let source = "pub enum Pair[T] { Empty Value(T, vec[string]), } fn main() {}";
    let declarations = parse_declarations("case.ae", source).unwrap();
    let DeclarationKind::Enum { variants } = &declarations[0].kind else {
        panic!("expected enum declaration");
    };
    assert_eq!(variants.len(), 2);
    assert_eq!(&source[variants[0].range.clone()], "Empty");
    assert_eq!(
        &source[variants[1].range.clone()],
        "Value(T, vec[string])"
    );
    assert_eq!(&source[variants[1].payload[0].clone()], "T");
    assert_eq!(&source[variants[1].payload[1].clone()], "vec[string]");
    assert_eq!(declarations[1].name, "main");
    assert!(
        parse_declarations("case.ae", include_str!("../../../../examples/enums.ae")).is_ok()
    );
}

#[test]
fn missing_parameter_delimiter_recovers_at_the_following_declaration() {
    let source = "fn broken(value: i64 { print(1); }\npub struct Next[T] { value: T }\nfn main() {}";
    let recovered = recover_declarations("case.ae", source);
    assert_eq!(recovered.diagnostics.len(), 1);
    let diagnostic = recovered.diagnostics.first().unwrap();
    assert_eq!(
        parse_declarations("case.ae", source).unwrap_err(),
        *diagnostic
    );
    let offset = source.find('{').unwrap();
    assert_eq!(
        diagnostic.primary.as_ref().unwrap().span.range,
        offset..offset + 1
    );
    assert_eq!(recovered.declarations.len(), 2);
    assert_eq!(recovered.declarations[0].name, "Next");
    assert_eq!(
        recovered.declarations[0].range.start,
        source.find("pub struct").unwrap()
    );
    assert_eq!(recovered.declarations[1].name, "main");
}

#[test]
fn declaration_recovery_combines_lexical_and_syntax_errors() {
    let source = "@ fn broken(value: i64 { } fn main() {}";
    let recovered = recover_declarations("case.ae", source);
    assert_eq!(recovered.diagnostics.len(), 2);
    assert_eq!(
        recovered.diagnostics[0],
        parse_declarations("case.ae", source).unwrap_err()
    );
    assert_eq!(recovered.diagnostics[0].code.as_deref(), Some("E0001"));
    assert_eq!(recovered.declarations.len(), 1);
    assert_eq!(recovered.declarations[0].name, "main");

    let damaged = format!("{} fn broken( {{ }}", "@ ".repeat(32));
    assert_eq!(recover_declarations("case.ae", &damaged).diagnostics.len(), 32);
}

#[test]
fn malformed_import_header_preserves_following_declarations() {
    let source = "use \"valid.ae\";\nuse \"missing-terminator.ae\"\npub struct Item { value: i64 }\nfn main() {}";
    let recovered = recover_declarations("case.ae", source);
    assert_eq!(recovered.diagnostics.len(), 1);
    assert_eq!(
        recovered.diagnostics[0],
        parse_declarations("case.ae", source).unwrap_err()
    );
    assert_eq!(recovered.declarations.len(), 2);
    assert_eq!(
        recovered.declarations[0].range.start,
        source.find("pub struct").unwrap()
    );
    assert_eq!(recovered.declarations[1].name, "main");
}

#[test]
fn reads_declarations_after_headers_in_the_module_example() {
    let source = include_str!("../../../../examples/modules/main.ae");
    let declarations = parse_declarations("main.ae", source).unwrap();
    assert_eq!(declarations.len(), 1);
    assert_eq!(declarations[0].name, "main");
    assert_eq!(declarations[0].range.start, source.find("fn main").unwrap());
    let recovered = recover_declarations("main.ae", source);
    assert!(recovered.diagnostics.is_empty());
    assert_eq!(recovered.declarations, declarations);
}

#[test]
fn recovery_caps_repeated_declaration_errors() {
    let source = format!("{}fn main() {{}}", "fn broken( { }\n".repeat(40));
    let recovered = recover_declarations("case.ae", &source);
    assert_eq!(recovered.diagnostics.len(), 32);
    assert!(recovered.declarations.is_empty());
    assert!(recovered.diagnostics.windows(2).all(|pair| {
        pair[0].primary.as_ref().unwrap().span.range.start
            < pair[1].primary.as_ref().unwrap().span.range.start
    }));
}
