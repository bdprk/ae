"""Unit tests for the stable-std doc-comment gate (no file I/O)."""

import unittest

import std_doc_check


class PublicItemsTest(unittest.TestCase):
    def test_finds_public_declarations_and_inherent_methods(self) -> None:
        text = (
            "pub trait T {\n"
            "    fn required(&self);\n"
            "}\n"
            "pub struct S {\n"
            "    field: i64,\n"
            "}\n"
            "impl S {\n"
            "    pub fn method(&self) -> i64 { return 0; }\n"
            "}\n"
            "impl Drop for S {\n"
            "    fn drop(&mut self) {}\n"
            "}\n"
            "pub fn free() -> i64 { return 1; }\n"
            "fn private() -> i64 { return 2; }\n"
        )
        self.assertEqual(
            std_doc_check.public_items(text),
            [
                (1, "trait", "T"),
                (4, "struct", "S"),
                (8, "method", "method"),
                (13, "fn", "free"),
            ],
        )


class DocCommentTest(unittest.TestCase):
    def test_block_accepts_prose_and_attributes(self) -> None:
        lines = [
            "// internal note",
            "/// Public doc.",
            "// more prose",
            "#[derive(Copy)]",
            "pub struct S {",
        ]
        self.assertTrue(std_doc_check.has_doc_comment(lines, 4))

    def test_plain_comment_is_not_a_doc_comment(self) -> None:
        lines = ["// Just a comment.", "pub fn f() {}"]
        self.assertFalse(std_doc_check.has_doc_comment(lines, 1))

    def test_no_comment_above_the_declaration_is_missing(self) -> None:
        lines = ["pub fn f() {}", "pub fn g() {}"]
        self.assertFalse(std_doc_check.has_doc_comment(lines, 0))


if __name__ == "__main__":
    unittest.main()
