#!/usr/bin/env python3
"""Spec ↔ conformance traceability (S2.3 first rung).

Every conformance case in the baseline must be referenced by at least one
`spec/*.md` chapter, and every `Cnnn` reference in `spec/` must name a
baseline case. The full roadmap goal (rule ids per paragraph) builds on this
gate; this rung makes the two directions checkable today.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPEC = ROOT / "spec"
BASELINE = ROOT / "tests" / "conformance-baseline.txt"
CASE = re.compile(r"\bC\d{3}\b")


def main() -> int:
    baseline = {
        line.strip()
        for line in BASELINE.read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.startswith("#")
    }
    referenced: set[str] = set()
    for path in sorted(SPEC.rglob("*.md")):
        referenced |= set(CASE.findall(path.read_text(encoding="utf-8")))
    errors = []
    for case in sorted(baseline - referenced):
        errors.append(f"{case} is in the baseline but no spec chapter references it")
    for case in sorted(referenced - baseline):
        errors.append(f"{case} is referenced under spec/ but not in the baseline")
    if errors:
        for error in errors:
            print(f"spec-coverage: {error}", file=sys.stderr)
        return 1
    print(f"spec-coverage: {len(baseline)} cases referenced by spec chapters, 0 dangling")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
