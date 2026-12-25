"""Phase 0 freeze gate: frozen legacy paths may shrink, never grow."""

import json
import tempfile
import unittest
from pathlib import Path

import legacy_freeze


class LegacyFreezeTests(unittest.TestCase):
    def test_growth_is_reported(self):
        previous = {"std": {"files": 2, "lines": 10}}
        current = {"std": {"files": 3, "lines": 12}}
        errors = legacy_freeze.growth_errors(previous, current)
        self.assertTrue(any("file count grew" in error for error in errors))
        self.assertTrue(any("line count grew" in error for error in errors))

    def test_shrink_is_allowed(self):
        previous = {rel: {"files": 4, "lines": 20} for rel in legacy_freeze.FROZEN}
        current = {rel: {"files": 3, "lines": 10} for rel in legacy_freeze.FROZEN}
        self.assertEqual(legacy_freeze.growth_errors(previous, current), [])

    def test_checked_in_baseline_matches_tree(self):
        current = legacy_freeze.snapshot()
        baseline = json.loads(
            legacy_freeze.BASELINE.read_text(encoding="utf-8")
        )
        self.assertEqual(legacy_freeze.growth_errors(baseline, current), [])

    def test_measure_counts_nested_files(self):
        root = Path(tempfile.mkdtemp())
        nested = root / "std" / "core"
        nested.mkdir(parents=True)
        (nested / "a.ae").write_text("fn a() {}\n", encoding="utf-8", newline="\n")
        stats = legacy_freeze.measure_path(root / "std")
        self.assertEqual(stats["files"], 1)
        self.assertEqual(stats["lines"], 1)


if __name__ == "__main__":
    unittest.main()
