"""R4.1 unit tests: the std layering check resolves imports, keeps core
self-contained, and reports violations with file context. The registry tests
cover the §6.3 whitelist + freeze gate (spec/std-module-registry.json)."""

import json
import tempfile
import unittest
from pathlib import Path

import std_layering


class LayeringTests(unittest.TestCase):
    def build(self, files: dict[str, str]) -> Path:
        root = Path(tempfile.mkdtemp())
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

    def test_real_std_tree_holds(self):
        violations = std_layering.check()
        self.assertEqual(
            violations, [],
            f"the real std tree violates layering: {violations[:8]}",
        )


class RegistryTests(unittest.TestCase):
    """Whitelist + freeze gate on spec/std-module-registry.json."""

    def build(self, files: dict[str, str]) -> tuple[Path, Path]:
        root = Path(tempfile.mkdtemp())
        std_root = root / "std"
        for name, source in files.items():
            target = std_root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(source, encoding="utf-8", newline="\n")
        registry = root / "spec" / "std-module-registry.json"
        return std_root, registry

    def test_synced_registry_passes(self):
        std_root, registry = self.build({
            "core/lower.ae": "pub fn value() -> i64 { return 1; }\n",
            "alloc/vector.ae": "pub fn push() -> i64 { return 2; }\n",
        })
        std_layering.write_registry(std_root, registry)
        report, violations = std_layering.check_registry(std_root, registry)
        self.assertEqual(violations, [])
        self.assertEqual(report["modules"], 2)
        self.assertEqual(report["by_status"]["frozen"], 2)

    def test_unregistered_file_is_flagged(self):
        std_root, registry = self.build({"core/lower.ae": "pub fn value() -> i64 { return 1; }\n"})
        std_layering.write_registry(std_root, registry)
        (std_root / "core" / "sneaky.ae").write_text("// new micro-file\n", encoding="utf-8")
        _, violations = std_layering.check_registry(std_root, registry)
        self.assertEqual(len(violations), 1)
        self.assertIn("core/sneaky.ae is not registered", violations[0])

    def test_stale_entry_is_flagged(self):
        std_root, registry = self.build({"core/lower.ae": "// a\n// b\n"})
        std_layering.write_registry(std_root, registry)
        (std_root / "core" / "lower.ae").unlink()
        _, violations = std_layering.check_registry(std_root, registry)
        self.assertEqual(len(violations), 1)
        self.assertIn("registered but missing on disk", violations[0])

    def test_frozen_growth_is_flagged(self):
        std_root, registry = self.build({"core/lower.ae": "// a\n// b\n"})
        std_layering.write_registry(std_root, registry)
        (std_root / "core" / "lower.ae").write_text("// a\n// b\n// c\n", encoding="utf-8")
        _, violations = std_layering.check_registry(std_root, registry)
        self.assertEqual(len(violations), 1)
        self.assertIn("grew from 2 to 3 lines (frozen ratchet)", violations[0])

    def test_frozen_shrink_passes_and_is_reported(self):
        std_root, registry = self.build({"core/lower.ae": "// a\n// b\n"})
        std_layering.write_registry(std_root, registry)
        (std_root / "core" / "lower.ae").write_text("// a\n", encoding="utf-8")
        report, violations = std_layering.check_registry(std_root, registry)
        self.assertEqual(violations, [])
        self.assertEqual(report["shrank"], ["core/lower.ae"])

    def test_stable_module_may_grow(self):
        std_root, registry = self.build({"core/lower.ae": "// a\n"})
        std_layering.write_registry(std_root, registry)
        data = json.loads(registry.read_text(encoding="utf-8"))
        data["modules"]["core/lower.ae"]["status"] = "stable"
        registry.write_text(json.dumps(data), encoding="utf-8")
        (std_root / "core" / "lower.ae").write_text("// a\n// b\n// c\n", encoding="utf-8")
        _, violations = std_layering.check_registry(std_root, registry)
        self.assertEqual(violations, [])

    def test_unknown_status_and_layer_are_flagged(self):
        std_root, registry = self.build({"core/lower.ae": "// a\n"})
        std_layering.write_registry(std_root, registry)
        data = json.loads(registry.read_text(encoding="utf-8"))
        data["modules"]["core/lower.ae"] = {"layer": "galaxy", "status": "magic", "lines": 1}
        registry.write_text(json.dumps(data), encoding="utf-8")
        _, violations = std_layering.check_registry(std_root, registry)
        self.assertEqual(len(violations), 2)
        self.assertTrue(any("unknown layer" in v for v in violations))
        self.assertTrue(any("unknown status" in v for v in violations))

    def test_missing_registry_is_a_violation(self):
        std_root, registry = self.build({"core/lower.ae": "// a\n"})
        _, violations = std_layering.check_registry(std_root, registry)
        self.assertEqual(len(violations), 1)
        self.assertIn("does not exist", violations[0])

    def test_write_registry_preserves_status_and_baseline(self):
        std_root, registry = self.build({
            "core/lower.ae": "// a\n// b\n",
            "core/frozen_keep.ae": "// f\n",
        })
        std_layering.write_registry(std_root, registry)
        data = json.loads(registry.read_text(encoding="utf-8"))
        data["modules"]["core/lower.ae"]["status"] = "deprecated"
        registry.write_text(json.dumps(data), encoding="utf-8")
        # Grow both files and add a new one, then re-sync without --tighten.
        (std_root / "core" / "lower.ae").write_text("// a\n// b\n// c\n", encoding="utf-8")
        (std_root / "core" / "frozen_keep.ae").write_text("// f\n// g\n", encoding="utf-8")
        (std_root / "alloc").mkdir(parents=True, exist_ok=True)
        (std_root / "alloc" / "fresh.ae").write_text("// new\n", encoding="utf-8")
        summary = std_layering.write_registry(std_root, registry)
        self.assertEqual(summary["added"], ["alloc/fresh.ae"])
        data = json.loads(registry.read_text(encoding="utf-8"))
        entry = data["modules"]["core/lower.ae"]
        self.assertEqual(entry["status"], "deprecated")
        self.assertEqual(entry["lines"], 2)
        self.assertEqual(data["modules"]["alloc/fresh.ae"]["status"], "frozen")
        # The frozen ratchet still fires after the re-sync; the deprecated
        # module may grow freely.
        _, violations = std_layering.check_registry(std_root, registry)
        self.assertEqual(len(violations), 1)
        self.assertIn("core/frozen_keep.ae grew from 1 to 2 lines", violations[0])

    def test_tighten_rebaselines_frozen_modules(self):
        std_root, registry = self.build({"core/lower.ae": "// a\n"})
        std_layering.write_registry(std_root, registry)
        (std_root / "core" / "lower.ae").write_text("// a\n// b\n", encoding="utf-8")
        std_layering.write_registry(std_root, registry, tighten=True)
        report, violations = std_layering.check_registry(std_root, registry)
        self.assertEqual(violations, [])
        self.assertEqual(report["shrank"], [])
        data = json.loads(registry.read_text(encoding="utf-8"))
        self.assertEqual(data["modules"]["core/lower.ae"]["lines"], 2)

    def test_real_registry_matches_real_tree(self):
        _, violations = std_layering.check_registry()
        self.assertEqual(
            violations, [],
            f"the real std tree violates the registry gate: {violations[:8]}",
        )


if __name__ == "__main__":
    unittest.main()
