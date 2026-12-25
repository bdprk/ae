"""Phase 0 baseline helper reports a missing binary instead of crashing."""

import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "refactor_baseline.py"


class RefactorBaselineTests(unittest.TestCase):
    def test_missing_binary_exits_2(self):
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "--ae", str(ROOT / "no-such-ae")],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 2)
        self.assertIn("missing ae binary", result.stderr)


if __name__ == "__main__":
    unittest.main()
