import io
import json
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

from scripts import check_v1_readiness as gate


class ReadinessTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for sources, fixtures in gate.MATRIX.values():
            self.assertTrue(sources and fixtures)
            for path in sources + fixtures:
                self.write(path, "sample")

    def write(self, path, content):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")

    def invoke(self, *args):
        out = io.StringIO()
        with redirect_stdout(out):
            code = gate.main(args, self.root)
        return code, out.getvalue()

    def test_blueprint_rows(self):
        doc = gate.ROOT / "docs/architecture/new-1.0-architecture.md"
        table = doc.read_text(encoding="utf-8").split("| Capability |")[1].split("\n\n")[0]
        names = [line.split("|")[1].strip() for line in table.splitlines()[2:]]
        self.assertEqual(len(names), 9)
        self.assertCountEqual(names, gate.MATRIX)

    def test_structure_does_not_certify_release(self):
        code, output = self.invoke("--json")
        report = json.loads(output)
        self.assertEqual(code, 0)
        self.assertTrue(report["structural_ok"])
        self.assertEqual(report["release_status"], "unverified")

    def test_ledger_independent_of_structure(self):
        self.write("docs/stabilization/known-issues.md",
                   "| F1 | P0 | collections | open |\n"
                   "| F6 | P1 | alloc | partial |\n"
                   "| F8 | P1 | evidence | fixed |\n")
        code, output = self.invoke("--json")
        report = json.loads(output)
        self.assertEqual(code, 0)
        self.assertEqual(report["release_status"], "blocked")
        self.assertEqual([i["id"] for i in report["open_issues"]], ["F1", "F6"])

    def test_reports_multiple_source_failures(self):
        (self.root / "crates/ae-ty/src/lib.rs").unlink()
        self.write("std/std/process.ae", " \n")
        code, output = self.invoke()
        self.assertEqual(code, 1)
        self.assertIn("FAIL Types and packages", output)
        self.assertIn("crates/ae-ty/src/lib.rs: missing", output)
        self.assertIn("std/std/process.ae: empty", output)
        self.assertIn("PASS Policy", output)

    def test_fixture_and_expected_output_required(self):
        self.write("tests/run/fs_link.stdout", "")
        (self.root / "tests/run/fs_atomic.ae").unlink()
        code, output = self.invoke("--json")
        self.assertEqual(code, 1)
        row = json.loads(output)["capabilities"]["Workspace edits"]
        self.assertFalse(row["ok"])
        self.assertEqual(len(row["problems"]), 2)


if __name__ == "__main__":
    unittest.main()
