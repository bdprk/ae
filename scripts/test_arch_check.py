"""Unit tests for the architecture ratchet."""

import tempfile
import unittest
from pathlib import Path

import arch_check


def build(files: dict[str, str]) -> Path:
    root = Path(tempfile.mkdtemp())
    for name, source in files.items():
        target = root / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(source, encoding="utf-8", newline="\n")
    return root


class SizeRuleTests(unittest.TestCase):
    def test_new_oversized_file_is_reported(self):
        root = build({"crates/a/src/big.rs": "x\n" * 1001})
        violations = arch_check.check_sizes(root, baseline={})
        self.assertEqual(len(violations), 1)
        self.assertIn("exceeds the 1000-line limit", violations[0])

    def test_ceiling_allows_shrink_but_not_growth(self):
        root = build({"crates/a/src/big.rs": "x\n" * 1200})
        baseline = {"crates/a/src/big.rs": 1300}
        self.assertEqual(arch_check.check_sizes(root, baseline), [])
        root = build({"crates/a/src/big.rs": "x\n" * 1301})
        violations = arch_check.check_sizes(root, baseline)
        self.assertEqual(len(violations), 1)
        self.assertIn("grew from the accepted 1300 lines to 1301", violations[0])

    def test_allowlisted_file_at_limit_must_be_removed(self):
        root = build({"crates/a/src/big.rs": "x\n" * 1000})
        violations = arch_check.check_sizes(
            root, baseline={"crates/a/src/big.rs": 1200}
        )
        self.assertEqual(len(violations), 1)
        self.assertIn("remove it from BASELINE", violations[0])

    def test_mod_rs_has_a_tighter_limit(self):
        root = build({"crates/a/src/mod.rs": "x\n" * 501})
        violations = arch_check.check_sizes(root, baseline={})
        self.assertEqual(len(violations), 1)
        self.assertIn("500-line limit", violations[0])


class CrateRankTests(unittest.TestCase):
    def manifest(self, name: str, dependencies: str = "") -> str:
        return (
            "[package]\n"
            f'name = "{name}"\n'
            'version = "0.1.0"\n'
            "\n[dependencies]\n"
            f"{dependencies}"
        )

    def test_upward_dependency_is_reported(self):
        root = build({
            "Cargo.toml": self.manifest("ae", 'a = { path = "crates/a" }\n'),
            "crates/a/Cargo.toml": self.manifest(
                "a", 'b = { path = "../b" }\n'
            ),
            "crates/b/Cargo.toml": self.manifest("b"),
        })
        violations = arch_check.check_crate_ranks(
            root, ranks={"ae": 2, "a": 0, "b": 1}
        )
        self.assertEqual(len(violations), 1)
        self.assertIn("a (rank 0) depends on b (rank 1)", violations[0])

    def test_downward_dependency_passes(self):
        root = build({
            "Cargo.toml": self.manifest("ae", 'a = { path = "crates/a" }\n'),
            "crates/a/Cargo.toml": self.manifest(
                "a", 'b = { path = "../b" }\n'
            ),
            "crates/b/Cargo.toml": self.manifest("b"),
        })
        self.assertEqual(
            arch_check.check_crate_ranks(root, ranks={"ae": 2, "a": 1, "b": 0}),
            [],
        )

    def test_unknown_crate_must_be_ranked(self):
        root = build({
            "Cargo.toml": self.manifest("ae"),
            "crates/a/Cargo.toml": self.manifest("a"),
        })
        violations = arch_check.check_crate_ranks(root, ranks={"ae": 1})
        self.assertEqual(len(violations), 1)
        self.assertIn("package 'a' has no rank", violations[0])

    def test_missing_path_dependency_is_reported(self):
        root = build({
            "crates/a/Cargo.toml": self.manifest(
                "a", 'missing = { path = "../missing" }\n'
            ),
        })
        violations = arch_check.check_crate_ranks(root, ranks={"a": 0})
        self.assertEqual(len(violations), 1)
        self.assertIn("has no Cargo.toml", violations[0])


class GlobalStateTests(unittest.TestCase):
    def test_thread_local_in_production_is_reported(self):
        root = build({
            "crates/a/src/state.rs": "thread_local! { static X: i64 = 0; }\n",
        })
        violations = arch_check.check_thread_local(root)
        self.assertEqual(len(violations), 1)
        self.assertIn("thread_local! registry", violations[0])

    def test_thread_local_in_tests_is_allowed(self):
        root = build({
            "crates/a/src/tests.rs": "thread_local! { static X: i64 = 0; }\n",
        })
        self.assertEqual(arch_check.check_thread_local(root), [])


class RealTreeTests(unittest.TestCase):
    def test_real_tree_holds(self):
        violations = arch_check.check()
        self.assertEqual(violations, [], f"architecture debt: {violations[:8]}")


if __name__ == "__main__":
    unittest.main()