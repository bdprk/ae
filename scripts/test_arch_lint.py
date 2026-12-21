"""Architecture policy tests using small synthetic workspaces."""

import tempfile
import unittest
from pathlib import Path

import arch_lint


class CrateDagTests(unittest.TestCase):
    def test_missing_and_duplicate_packages(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            manifest = '[package]\nname = "ae-syntax"\n[dependencies]\nae-span = "1"\n'
            (root / "Cargo.toml").write_text(manifest)
            duplicate = root / "crates" / "duplicate"
            duplicate.mkdir(parents=True)
            (duplicate / "Cargo.toml").write_text(manifest)
            _, errors = arch_lint.check_crate_dag(root)
            self.assertTrue(any("duplicate package ae-syntax" in e for e in errors))
            self.assertIn("DAG: missing internal dependency ae-syntax -> ae-span", errors)

    def test_driver_and_layout_boundaries(self):
        policy = arch_lint.ALLOWED_CRATE_DEPS
        self.assertNotIn("ae-hir", policy["ae-compiler"])
        self.assertNotIn("ae-ty", policy["ae"])
        self.assertEqual(policy["ae-layout"], {"ae-ty"})
