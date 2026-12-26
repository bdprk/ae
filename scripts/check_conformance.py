#!/usr/bin/env python3
"""Conformance registry gate (S1.D.5 / M8.1.01).

The policy: conformance cases are append-only. This script checks three
sources agree and that no case id from the checked-in baseline disappeared:

1. `docs/conformance.md` rows name a case id and a test name;
2. `tests/conformance.rs` defines a `fn <test_name>` for every row;
3. `tests/conformance-baseline.txt` lists every id ever shipped; removing one
   fails the gate (a changed outcome needs a NEW id, not an edited old one).
"""

from __future__ import annotations

import argparse
import subprocess
from collections import Counter
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOC = ROOT / "docs" / "conformance.md"
TESTS = ROOT / "tests" / "conformance.rs"
BASELINE = ROOT / "tests" / "conformance-baseline.txt"

ROW = re.compile(r"^\|\s*(C\d{3})\s*\|[^|]*\|\s*`([a-z0-9_]+)`\s*\|$", re.MULTILINE)
FN = re.compile(r"^fn\s+([a-z0-9_]+)\s*\(", re.MULTILINE)


def history_errors(previous, current, baseline):
    errors = []
    for label, values in (("registry", [cid for cid, _ in current]),
                          ("baseline", baseline)):
        for cid, count in Counter(values).items():
            if count > 1:
                errors.append(f"duplicate {label} id {cid}")
    bindings = dict(current)
    for cid, test in previous:
        if bindings.get(cid) != test:
            errors.append(f"{cid} must retain its original test {test}")
    return errors


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--base", help="compare registry bindings with a Git commit")
    args = parser.parse_args()
    previous = []
    if args.base:
        old = subprocess.check_output(
            ["git", "show", f"{args.base}:docs/conformance.md"],
            cwd=ROOT, encoding="utf-8")
        previous = ROW.findall(old)
        if not previous:
            parser.error("base registry has no readable cases")
    doc_text = DOC.read_text(encoding="utf-8")
    rows = {cid: test for cid, test in ROW.findall(doc_text)}
    if not rows:
        print(f"{DOC}: no conformance rows found", file=sys.stderr)
        return 1
    test_text = TESTS.read_text(encoding="utf-8")
    defined = set(FN.findall(test_text))
    errors: list[str] = []
    for cid, test in sorted(rows.items()):
        if test not in defined:
            errors.append(f"{cid} names `{test}`, which tests/conformance.rs does not define")
    # A test named cNNN_* must be registered.
    for test in sorted(defined):
        match = re.match(r"^(c\d{3})_", test)
        if match and match.group(1).upper() not in {cid.upper() for cid in rows}:
            errors.append(f"test `{test}` is not registered in docs/conformance.md")
    baseline = [line.strip() for line in BASELINE.read_text(encoding="utf-8").splitlines() if line.strip() and not line.startswith("#")]
    errors.extend(history_errors(previous, ROW.findall(doc_text), baseline))
    for cid in baseline:
        if cid not in rows:
            errors.append(f"baseline case {cid} disappeared from docs/conformance.md (cases are append-only)")
    missing_from_baseline = sorted(set(rows) - set(baseline))
    if missing_from_baseline:
        errors.append(
            "new cases must be appended to tests/conformance-baseline.txt: "
            + ", ".join(missing_from_baseline)
        )
    if errors:
        for error in errors:
            print(f"conformance: {error}", file=sys.stderr)
        return 1
    print(f"conformance: {len(rows)} cases registered, {len(baseline)} in the baseline, all present")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
