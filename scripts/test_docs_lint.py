#!/usr/bin/env python3
"""Unit tests for scripts/docs_lint.py."""

import tempfile
import unittest
from pathlib import Path

import docs_lint


class DocsLintTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        (self.root / "docs").mkdir()

    def tearDown(self):
        self._tmp.cleanup()

    def write(self, relative, text):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def issues(self, *files):
        return docs_lint.lint_files(self.root, [self.root / f for f in files])

    def test_live_relative_link_passes(self):
        self.write("docs/target.md", "# Target\n")
        self.write("docs/source.md", "[target](target.md)\n")
        self.assertEqual(self.issues("docs/source.md"), [])

    def test_missing_relative_link_fails(self):
        self.write("docs/source.md", "[gone](gone.md)\n")
        issues = self.issues("docs/source.md")
        self.assertEqual(len(issues), 1)
        self.assertEqual(issues[0].target, "gone.md")
        self.assertEqual(issues[0].line, 1)

    def test_external_and_anchor_links_are_skipped(self):
        self.write(
            "docs/source.md",
            "[web](https://example.com/x) [mail](mailto:a@b.c) [here](#section)\n",
        )
        self.assertEqual(self.issues("docs/source.md"), [])

    def test_fenced_code_and_inline_code_are_ignored(self):
        self.write(
            "docs/source.md",
            "```md\n[gone](gone.md)\n```\nUse `[gone](gone.md)` literally.\n",
        )
        self.assertEqual(self.issues("docs/source.md"), [])

    def test_reference_definition_is_checked(self):
        self.write("docs/source.md", "[label]: missing.md\n")
        issues = self.issues("docs/source.md")
        self.assertEqual(len(issues), 1)
        self.assertEqual(issues[0].target, "missing.md")

    def test_percent_encoded_path(self):
        self.write("docs/with space.md", "# Space\n")
        self.write("docs/source.md", "[space](with%20space.md)\n")
        self.assertEqual(self.issues("docs/source.md"), [])

    def test_parent_directory_link(self):
        self.write("target.md", "# Root target\n")
        self.write("docs/source.md", "[up](../target.md)\n")
        self.assertEqual(self.issues("docs/source.md"), [])

    def test_directory_link(self):
        (self.root / "docs" / "guide").mkdir()
        self.write("docs/source.md", "[guide](guide/)\n")
        self.assertEqual(self.issues("docs/source.md"), [])

    def test_visible_lines_preserve_line_numbers(self):
        text = "first\n```\ncode\n```\n[fifth](x.md)\n"
        lines = docs_lint.visible_lines(text)
        self.assertEqual(len(lines), 5)
        self.assertEqual(lines[4], "[fifth](x.md)")


if __name__ == "__main__":
    unittest.main()