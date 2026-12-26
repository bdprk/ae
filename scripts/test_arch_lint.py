#!/usr/bin/env python3
"""Unit tests for scripts/arch_lint.py."""

import pathlib
import tempfile
import unittest

import arch_lint


class StripCfgTestModulesTests(unittest.TestCase):
    def test_blanks_test_module_but_keeps_production_code(self):
        src = (
            "use ae_hir::Edition;\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    use ae_hir::{Edition, lower};\n"
            "    fn t() { assert_eq!(Edition::E2027, Edition::E2027); }\n"
            "}\n"
            "fn real() -> Edition { Edition::E2026 }\n"
        )
        out = arch_lint.strip_cfg_test_modules(src)
        self.assertIn("use ae_hir::Edition;", out)
        self.assertIn("fn real() -> Edition { Edition::E2026 }", out)
        self.assertNotIn("assert_eq!", out)
        # Line count is preserved so reported line numbers stay meaningful.
        self.assertEqual(len(out.splitlines()), len(src.splitlines()))

    def test_keeps_string_braces_balanced(self):
        src = (
            "#[cfg(test)]\n"
            "mod tests {\n"
            '    fn t() { let s = "{ \\"nested\\" }"; assert!(s.len() > 0); }\n'
            "}\n"
            "fn after() {}\n"
        )
        out = arch_lint.strip_cfg_test_modules(src)
        self.assertIn("fn after() {}", out)
        self.assertNotIn("nested", out)

    def test_plain_text_untouched(self):
        src = "fn main() { println!(\"hi\"); }\n"
        self.assertEqual(arch_lint.strip_cfg_test_modules(src), src)


class EvalSizeExprTests(unittest.TestCase):
    def test_evaluates_literals_and_consts(self):
        consts = {"BIG": "64 * 1024 * 1024"}
        self.assertEqual(
            arch_lint._eval_size_expr("256 * 1024 * 1024", {}), 256 * 1024 * 1024
        )
        self.assertEqual(arch_lint._eval_size_expr("BIG / 2", consts), 32 * 1024 * 1024)
        self.assertEqual(arch_lint._eval_size_expr("(1 + 3) * 1024", {}), 4096)

    def test_rejects_non_arithmetic(self):
        with self.assertRaises(ValueError):
            arch_lint._eval_size_expr("some_dynamic_value()", {})
        with self.assertRaises(ValueError):
            arch_lint._eval_size_expr("UNKNOWN_CONST", {})

    def test_rejects_const_cycles(self):
        consts = {"A": "B", "B": "A"}
        with self.assertRaises(ValueError):
            arch_lint._eval_size_expr("A", consts)


class CheckStackSizesTests(unittest.TestCase):
    REL = "crates/demo/src/lib.rs"

    def setUp(self):
        # Isolate the module-level ratchet so fixture runs see no staleness
        # noise from the real workspace entries.
        self._orig_ratchet = dict(arch_lint.STACK_BUDGET_RATCHET)
        arch_lint.STACK_BUDGET_RATCHET.clear()

    def tearDown(self):
        arch_lint.STACK_BUDGET_RATCHET.clear()
        arch_lint.STACK_BUDGET_RATCHET.update(self._orig_ratchet)

    def _fixture(self, lib_src: str):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        (root / "crates" / "demo" / "src").mkdir(parents=True)
        (root / "crates" / "demo" / "src" / "lib.rs").write_text(
            lib_src, encoding="utf-8"
        )
        return root

    def _run(self, root, src=None):
        path = root / self.REL
        if src is not None:
            path.write_text(src, encoding="utf-8")
        return arch_lint.check_stack_sizes(root, [path])

    def test_flags_unratcheted_large_stack(self):
        root = self._fixture("")
        _, violations = self._run(
            root,
            "fn f() { std::thread::Builder::new()"
            ".stack_size(8 * 1024 * 1024).spawn(|| {}); }\n",
        )
        self.assertTrue(any(v.startswith("STACK:") for v in violations))

    def test_small_stack_passes(self):
        root = self._fixture("")
        _, violations = self._run(
            root,
            "fn f() { std::thread::Builder::new()"
            ".stack_size(512 * 1024).spawn(|| {}); }\n",
        )
        self.assertEqual(violations, [])

    def test_ratchet_growth_and_resolution(self):
        arch_lint.STACK_BUDGET_RATCHET[self.REL] = 16 * 1024 * 1024
        root = self._fixture("")
        _, violations = self._run(
            root,
            "const BIG: usize = 16 * 1024 * 1024;\n"
            "fn f() { std::thread::Builder::new()"
            ".stack_size(BIG * 2).spawn(|| {}); }\n",
        )
        self.assertTrue(any("grew stack_size" in v for v in violations))

        arch_lint.STACK_BUDGET_RATCHET[self.REL] = 32 * 1024 * 1024
        _, violations = self._run(root)
        self.assertEqual(violations, [])

    def test_stale_ratchet_flagged(self):
        arch_lint.STACK_BUDGET_RATCHET[self.REL] = 16 * 1024 * 1024
        root = self._fixture("")
        _, violations = self._run(root, "fn f() {}\n")
        self.assertTrue(
            any("no longer has a stack_size call" in v for v in violations)
        )

    def test_unresolvable_argument_flagged(self):
        root = self._fixture("")
        _, violations = self._run(
            root,
            "fn f(size: usize) { std::thread::Builder::new()"
            ".stack_size(size).spawn(|| {}); }\n",
        )
        self.assertTrue(any("unresolvable stack_size" in v for v in violations))


class EditionIsolationTests(unittest.TestCase):
    def _typeck_fixture(self, src: str):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        src_dir = root / "crates" / "ae-typeck" / "src"
        src_dir.mkdir(parents=True)
        (src_dir / "lib.rs").write_text(src, encoding="utf-8")
        return root, src_dir / "lib.rs"

    def test_flags_edition_in_isolated_crate_outside_tests(self):
        root, path = self._typeck_fixture(
            "use ae_hir::Edition;\nfn pick(e: Edition) -> Edition { e }\n"
        )
        _, violations = arch_lint.check_compiler_purity(root, [path])
        self.assertTrue(any(v.startswith("EDITION:") for v in violations))

    def test_test_only_edition_fixture_passes(self):
        root, path = self._typeck_fixture(
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    use ae_hir::Edition;\n"
            "    fn t() { let _ = Edition::E2027; }\n"
            "}\n"
        )
        _, violations = arch_lint.check_compiler_purity(root, [path])
        self.assertEqual([v for v in violations if v.startswith("EDITION:")], [])


class RealWorkspaceSmokeTests(unittest.TestCase):
    def test_workspace_passes_all_gates(self):
        root = pathlib.Path(__file__).resolve().parent.parent
        report = arch_lint.run_lint(root)
        self.assertTrue(report["ok"], msg="\n".join(report["violations"]))
        # The two known deep-recursion fallbacks must stay ratcheted.
        self.assertEqual(
            sorted(arch_lint.STACK_BUDGET_RATCHET),
            ["crates/ae-compiler/src/frontend/driver.rs", "src/main.rs"],
        )


if __name__ == "__main__":
    unittest.main()