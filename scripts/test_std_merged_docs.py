"""Regression tests for documentation across std module merges."""

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import api_diff
import merge_family
import std_doc_check


class MergedDocTests(unittest.TestCase):
    def test_leading_docs_follow_declaration(self):
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "sample.ae"
            source.write_text("// Banner\n/// First\n/// Second\n#[stable]\npub struct S {}\n", encoding="utf-8")
            member = merge_family.parse_member(source, "sample.ae", set())
            self.assertEqual(member.header, ["// Banner"])
            self.assertEqual(member.items[0].lines[:3], ["/// First", "/// Second", "#[stable]"])

    def test_redirects_report_current_location_once(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            target = root / "std/core/new.ae"
            target.parent.mkdir(parents=True)
            target.write_text("/// Present\npub struct A {}\npub struct B {}\n", encoding="utf-8")
            with (
                patch.object(api_diff, "ROOT", root),
                patch.object(api_diff, "load_redirects", return_value={"std/old.ae": "core/new.ae"}),
                patch.object(std_doc_check, "ROOT", root),
                patch.object(std_doc_check, "STABLE_MODULES", ["std/old.ae", "std/core/new.ae"]),
            ):
                self.assertEqual(std_doc_check.missing_items(), (2, [("std/core/new.ae", 3, "struct", "B")]))


class ImportMergeTests(unittest.TestCase):
    def test_colliding_imports_are_rewritten_once(self):
        old = 'use "../std/core/a.ae";'
        new = 'use "../std/os/b.ae";'
        text = f"// header\r\n{old}\r\n{new}\r\nfn main() {{}}\r\n// {old}"
        expected = f"// header\r\n{new}\r\nfn main() {{}}\r\n// {old}"
        self.assertEqual(merge_family.rewrite_header(text, {old: new}), expected)
        self.assertEqual(merge_family.rewrite_header(expected, {old: new}), expected)
        self.assertEqual(merge_family.rewrite_header(old, {old: new}), new)

    def test_cross_layer_paths_are_relative_to_importer(self):
        importer = merge_family.STD / "core" / "consumer.ae"
        for original in ["./a.ae", "std/core/a.ae", "/std/core/a.ae"]:
            new = merge_family.retarget(importer, original, "os/b.ae")
            self.assertEqual(merge_family.resolve_import(importer, new), "os/b.ae")
