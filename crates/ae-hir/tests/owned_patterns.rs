use ae_hir::body::{PatternKind, Stmt, lower_package_source};

#[test]
fn nested_patterns_preserve_payload_order_and_locations() {
    let source = include_str!("../../../tests/run/pattern_matching_p25.ae");
    let hir = lower_package_source("pattern_matching_p25.ae", source, None).unwrap();
    let [inner, outer] = hir.enums.as_slice() else {
        panic!()
    };
    assert_ne!(inner.def, outer.def);
    assert_eq!(hir.visible["Outer"], outer.def);
    assert_eq!(outer.variants[1].name, "Pair");
    assert_eq!(outer.variants[1].payload, ["Inner", "Inner"]);
    assert!(inner.variants[2].payload.is_empty());
    let [Stmt::Match(_, arms, _)] = hir.functions[0].body.as_slice() else {
        panic!()
    };
    assert!(matches!(arms[3].pattern.kind, PatternKind::Wildcard));
    let PatternKind::Variant {
        owner,
        name_span,
        payload: Some(fields),
        ..
    } = &arms[2].pattern.kind
    else {
        panic!()
    };
    assert_eq!(owner, "Outer");
    assert_eq!(&source[name_span.clone()], "Pair");
    assert_eq!(fields.len(), 2);
    for (field, expected) in fields.iter().zip(["a", "b"]) {
        let PatternKind::Variant {
            payload: Some(items),
            ..
        } = &field.kind
        else {
            panic!()
        };
        assert_eq!(items[0].kind, PatternKind::Binding(expected.into()));
        assert_eq!(&source[items[0].span.clone()], expected);
    }
}

#[test]
fn generic_enum_impl_uses_the_enum_definition() {
    let source = include_str!("../../../tests/run/enum_generic_impls.ae");
    let hir = lower_package_source("enum_generic_impls.ae", source, None).unwrap();
    let opt = &hir.enums[0];
    assert_eq!(opt.type_params, ["T"]);
    assert_eq!(opt.variants[0].payload, ["T"]);
    let methods: Vec<_> = hir
        .functions
        .iter()
        .filter(|f| f.owner == Some(opt.def))
        .collect();
    assert_eq!(methods.len(), 3);
    assert_eq!(methods[0].params[0].1, "Opt[T]");
    assert_eq!(methods[2].result, "Opt[T]");
}
