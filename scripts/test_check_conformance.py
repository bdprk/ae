"""Unit test for the conformance registry gate (S1.D.5)."""

import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class ConformanceGateTest(unittest.TestCase):
    def test_the_checked_in_registry_passes(self) -> None:
        result = subprocess.run(
            [sys.executable, "-I", str(ROOT / "scripts" / "check_conformance.py")],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("cases registered", result.stdout)


if __name__ == "__main__":
    unittest.main()
