use super::*;

#[test]
fn collects_doc_blocks_with_their_declaration() {
    let source = "/// Adds.\n///\n/// ```ae\n/// fn main() { print(1); }\n/// ```\nfn add(a: i64) -> i64 { return a; }\n";
    let blocks = doc_blocks(source);
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].line, 1);
    assert!(blocks[0].text.contains("Adds."));
    assert_eq!(blocks[0].declaration, "fn add(a: i64) -> i64");
    let examples = doc_examples(source).unwrap();
    assert_eq!(examples.len(), 1);
    assert_eq!(examples[0].line, 3);
    assert_eq!(examples[0].source, "fn main() { print(1); }\n");
}

#[test]
fn unclosed_or_stray_fences_are_reported_with_their_line() {
    assert_eq!(doc_examples("/// ```ae\n/// fn main() {}\nfn main() {}\n").unwrap_err(),
        "line 1: doc-comment code fence is never closed");
    assert_eq!(doc_examples("/// ```\n").unwrap_err(),
        "line 1: doc-comment code fence closes without opening");
    assert!(doc_examples("// ```ae\n// not doc\nfn main() {}\n").unwrap().is_empty());
}

#[test]
fn declaration_skips_attributes() {
    let source = "/// x\n#[stable]\npub fn f() -> i64 { return 0; }\n";
    let blocks = doc_blocks(source);
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].declaration, "pub fn f() -> i64");
}

#[test]
fn blocks_stop_at_the_first_non_doc_line() {
    let source = "/// one\nfn a() {}\n/// two\n\nfn b() {}\n";
    let blocks = doc_blocks(source);
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].declaration, "fn a()");
    assert_eq!(blocks[1].declaration, "fn b()");
}
