"""R4.1 unit tests: the std layering check resolves imports, keeps core
self-contained, and reports violations with file context."""

import tempfile
import unittest
from pathlib import Path

import std_layering


class LayeringTests(unittest.TestCase):
    def test_allocator_externs_belong_to_bridge(self):
        declaration = 'pub extern "C" fn ae_std_free_aligned(p: *mut i64) -> *mut i64;'
        root = self.build({
            "alloc/bridge.ae": declaration,
            "alloc/client.ae": 'use "./bridge.ae";\n// ' + declaration,
            "alloc/duplicate.ae": declaration.removeprefix("pub "),
        })
        self.assertEqual(std_layering.check(root), [
            f"{Path('alloc/duplicate.ae')}: import ae_std_free_aligned from alloc/bridge.ae"
        ])

    def build(self, files: dict[str, str]) -> Path:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        for name, source in files.items():
            target = root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(source, encoding="utf-8", newline="\n")
        return root

    def test_missing_import_target_is_reported(self):
        root = self.build({"core/broken.ae": 'use "does_not_exist.ae";\n'})
        violations = std_layering.check(root)
        self.assertEqual(len(violations), 1)
        self.assertIn("does not resolve", violations[0])

    def test_core_reaching_up_is_reported(self):
        root = self.build({
            "core/lower.ae": "pub fn value() -> i64 { return 1; }\n",
            "std/io/hosted.ae": "pub fn hosted() -> i64 { return 2; }\n",
            "core/climber.ae": 'use "../std/io/hosted.ae";\n',
            "alloc/climber.ae": 'use "../compiler/model.ae";\n',
            "compiler/model.ae": 'use "../std/io/hosted.ae";\n',
        })
        violations = std_layering.check(root)
        self.assertEqual(len(violations), 3)
        self.assertIn("alloc imports higher layer compiler/model.ae", violations[0])
        self.assertIn("compiler imports higher layer std/io/hosted.ae", violations[1])
        self.assertIn("core imports higher layer std/io/hosted.ae", violations[2])

    def test_core_importing_core_and_hosted_importing_core_pass(self):
        root = self.build({
            "core/lower.ae": "pub fn value() -> i64 { return 1; }\n",
            "core/upper.ae": 'use "lower.ae";\n',
            "std/io/hosted.ae": 'use "../../core/lower.ae";\n',
        })
        self.assertEqual(std_layering.check(root), [])

    def test_same_layer_cycle_reports_both_modules(self):
        root = self.build({
            "net/a.ae": 'use "../std/b.ae";',
            "std/b.ae": 'use "../net/a.ae";',
        })
        violation, = std_layering.check(root)
        self.assertIn("std import cycle", violation)
        self.assertIn("net/a.ae", violation)
        self.assertIn("std/b.ae", violation)

    def test_directory_is_not_a_module(self):
        root = self.build({"core/a.ae": 'use ".";'})
        violation, = std_layering.check(root)
        self.assertIn("does not resolve", violation)

    def test_real_std_tree_holds(self):
        violations = std_layering.check()
        self.assertEqual(
            violations, [],
            f"the real std tree violates layering: {violations[:8]}",
        )


if __name__ == "__main__":
    unittest.main()
