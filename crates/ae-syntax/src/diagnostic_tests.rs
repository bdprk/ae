use super::*;

#[test]
fn lexical_error_codes_identify_distinct_failure_categories() {
    for (source, code) in [
        ("@", "E0001"),
        ("\"bad\\q\"", "E0002"),
        ("\"unterminated", "E0003"),
        ("\"line\nbreak\"", "E0004"),
        ("9223372036854775808", "E0005"),
        ("1e999", "E0007"),
        ("1e-999", "E0008"),
    ] {
        let diagnostic = lex_diagnostic(source).unwrap_err();
        assert_eq!(diagnostic.code.as_deref(), Some(code), "{source:?}");
    }
}

#[test]
fn token_ranges_cover_original_utf8_bytes_and_empty_eof() {
    let source = "// 中文\nlet word = \"😀\";";
    let tokens = lex(source).unwrap();
    let spellings: Vec<_> = tokens.iter().map(|token| &source[token.offset..token.end]).collect();
    assert_eq!(spellings, ["let", "word", "=", "\"😀\"", ";", ""]);
    let eof = tokens.last().unwrap();
    assert_eq!((eof.offset, eof.end), (source.len(), source.len()));
}

#[test]
fn strict_and_recovering_lexers_agree_on_string_literal_boundaries() {
    let prefix = "// \u{00e9}\n";
    let literal = r#""é\n\t\r\\\"""#;
    let source = format!("{prefix}{literal};");
    let strict = lex_diagnostic(&source).unwrap();
    let LexOutcome::Clean(recovered) = lex_recovered(&source) else {
        panic!("valid string did not lex cleanly");
    };
    assert_eq!(strict.len(), recovered.len());
    for (left, right) in strict.iter().zip(&recovered) {
        assert_eq!(left.kind, right.kind);
        assert_eq!((left.offset, left.end, left.line, left.column),
                   (right.offset, right.end, right.line, right.column));
    }
    let token = &strict[0];
    assert_eq!((token.offset, token.end), (prefix.len(), prefix.len() + literal.len()));
    assert_eq!(token.kind, Kind::Text(literal[1..literal.len() - 1].to_owned()));

    let unterminated = format!("{prefix}\"\\n");
    let strict = lex_diagnostic(&unterminated).unwrap_err();
    let LexOutcome::Fatal(recovered) = lex_recovered(&unterminated) else {
        panic!("unterminated string did not stop lexing");
    };
    assert_eq!(recovered, vec![strict.clone()]);
    assert_eq!(strict.code.as_deref(), Some("E0003"));
    assert_eq!(strict.primary.unwrap().span.range, prefix.len()..prefix.len() + 1);
}

#[test]
fn lexical_errors_keep_byte_offset_and_unicode_column() {
    let source = "// 中文\n  @";
    let diagnostic = lex_diagnostic(source).unwrap_err();
    let span = &diagnostic.primary.as_ref().unwrap().span;
    assert_eq!(span.range, source.find('@').unwrap()..source.find('@').unwrap() + 1);
    assert_eq!((span.line, span.column), (2, 3));
    assert_eq!(diagnostic.to_string(), lex(source).unwrap_err());
}

#[test]
fn lexical_error_spans_cover_unicode_character_and_unterminated_quote() {
    let diagnostic = lex_diagnostic("中").unwrap_err();
    assert_eq!(diagnostic.primary.unwrap().span.range, 0.."中".len());
    let diagnostic = lex_diagnostic("\"unterminated").unwrap_err();
    assert_eq!(diagnostic.primary.unwrap().span.range, 0..1);
}

#[test]
fn recovery_continues_after_complete_invalid_numeric_literals() {
    let source = "// 中文\n9223372036854775808 @ 1e999 1e-999";
    let errors = lex_with_diagnostics(source).unwrap_err();
    let codes: Vec<_> = errors.iter().map(|d| d.code.as_deref().unwrap()).collect();
    assert_eq!(codes, ["E0005", "E0001", "E0007", "E0008"]);
    for (error, needle) in errors.iter().zip(["9223372036854775808", "@", "1e999", "1e-999"]) {
        let span = &error.primary.as_ref().unwrap().span;
        assert_eq!(span.range.start, source.find(needle).unwrap());
        assert_eq!(span.line, 2);
    }
    assert_eq!(lex_diagnostic(source).unwrap_err(), errors[0]);
    let many = std::iter::repeat_n("9223372036854775808", 40).collect::<Vec<_>>().join(" ");
    assert_eq!(lex_with_diagnostics(&many).unwrap_err().len(), 32);
    assert!(lex_with_diagnostics("9223372036854775808 \"bad\\q\" @").unwrap_err().len() == 3);
}

#[test]
fn recovery_handles_closed_strings_with_bad_escapes() {
    let source = r#""bad\q \中 \" @ still string \z" @"#;
    let errors = lex_with_diagnostics(source).unwrap_err();
    let codes: Vec<_> = errors.iter().map(|d| d.code.as_deref().unwrap()).collect();
    assert_eq!(codes, ["E0002", "E0002", "E0002", "E0001"]);
    assert_eq!(lex_diagnostic(source).unwrap_err(), errors[0]);
    assert_eq!(errors[3].primary.as_ref().unwrap().span.range.start, source.rfind('@').unwrap());
    let many = format!("\"{}\" @", "\\q".repeat(40));
    assert_eq!(lex_with_diagnostics(&many).unwrap_err().len(), 32);
    for source in ["\"bad\\q", "\"bad\\q\n@", "\"bad\\q\0@"] {
        let errors = lex_with_diagnostics(source).unwrap_err();
        assert_eq!(errors.len(), 1, "{source:?}");
        assert_eq!(errors[0].code.as_deref(), Some("E0002"));
    }
}

#[test]
fn recovery_keeps_original_positions_and_stops_at_ambiguous_errors() {
    let errors = lex_with_diagnostics("中 @\n\"bad\\q\"").unwrap_err();
    assert_eq!(errors.len(), 3);
    let positions: Vec<_> = errors.iter().map(|d| {
        let span = &d.primary.as_ref().unwrap().span;
        (span.range.clone(), span.line, span.column)
    }).collect();
    assert_eq!(positions, vec![(0..3, 1, 1), (4..5, 1, 3), (10..11, 2, 5)]);
    assert!(errors[2].message.contains("unsupported string escape"));
    assert!(lex_with_diagnostics("fn main() {} // @").is_ok());
    assert_eq!(lex_with_diagnostics(&"@".repeat(40)).unwrap_err().len(), 32);
}
