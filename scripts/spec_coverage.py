#!/usr/bin/env python3
"""Pair spec rules with conformance cases (roadmap S2).

A *rule* is a normative line in ``spec/*.md`` that ends with a tag
``[R:<id>]``.  An id is ``chapter.slug`` and is unique across the directory.

A *case* is an ``.ae`` fixture under ``tests/{run,ui,types,resolve,hir}``
whose leading comment block names the rules it pins::

    // covers: R:closures.frame, R:closures.capture-by-value

Both directions are checked:

* a tagged rule with no case is a rule the suite does not exercise;
* a ``covers:`` tag with no matching rule is a case pinned to nothing.

Untagged text and fixtures are ignored on purpose: the corpus predates the
convention, so the tool reports only what has been annotated.  ``--check``
exits 1 when either list is non-empty, which is the S2 exit gate ("0 rules
without a case; 0 cases without a rule").
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPEC_DIR = ROOT / "spec"
CASE_DIRS = ["tests/run", "tests/ui", "tests/types", "tests/resolve", "tests/hir"]

RULE = re.compile(r"\[R:([A-Za-z0-9_.\-]+)\]")
COVERS = re.compile(r"covers:\s*(.+)")
COVERS_ID = re.compile(r"R:([A-Za-z0-9_.\-]+)")


def spec_rules() -> dict[str, tuple[str, int]]:
    rules: dict[str, tuple[str, int]] = {}
    for path in sorted(SPEC_DIR.glob("*.md")):
        for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            for rule in RULE.findall(line):
                if rule in rules:
                    raise SystemExit(
                        f"duplicate rule id '{rule}': {rules[rule][0]}:{rules[rule][1]} and {path.name}:{number}"
                    )
                rules[rule] = (path.name, number)
    return rules


def case_tags() -> dict[str, list[str]]:
    cases: dict[str, list[str]] = {}
    for directory in CASE_DIRS:
        for path in sorted((ROOT / directory).glob("*.ae")):
            rel = path.relative_to(ROOT).as_posix()
            head: list[str] = []
            for line in path.read_text(encoding="utf-8").splitlines():
                stripped = line.strip()
                if not stripped.startswith("//"):
                    break
                head.append(stripped)
            for line in head:
                match = COVERS.search(line)
                if not match:
                    continue
                for rule in COVERS_ID.findall(match.group(1)):
                    cases.setdefault(rule, []).append(rel)
    return cases


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true", help="exit 1 when a rule or a case is unpaired")
    parser.add_argument("--json", action="store_true", help="machine-readable report")
    args = parser.parse_args()

    rules = spec_rules()
    cases = case_tags()
    unpaired_rules = sorted(rule for rule in rules if rule not in cases)
    unpaired_cases = sorted(rule for rule in cases if rule not in rules)

    if args.json:
        print(json.dumps({
            "rules": len(rules),
            "cases": sum(len(v) for v in cases.values()),
            "rules_without_case": unpaired_rules,
            "cases_without_rule": unpaired_cases,
        }, indent=2))
    else:
        print(f"spec rules: {len(rules)}   tagged cases: {sum(len(v) for v in cases.values())}")
        print(f"rules without a case: {len(unpaired_rules)}")
        for rule in unpaired_rules:
            source, line = rules[rule]
            print(f"  {rule}  ({source}:{line})")
        print(f"cases without a rule: {len(unpaired_cases)}")
        for rule in unpaired_cases:
            for case in cases[rule]:
                print(f"  {rule}  ({case})")

    if args.check and (unpaired_rules or unpaired_cases):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
