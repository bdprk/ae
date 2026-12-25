#!/usr/bin/env python3
"""Fail if frozen legacy compiler, runtime, or std paths grow.

Phase 0 of the v2 refactor forbids new code in the dual-track leftovers:
frontend/mir, frontend/codegen, frontend/interp, runtime.c, runtime_ex.c,
and the current std/ tree. Shrinking is allowed so later phases can delete
those paths. The recorded ceiling lives in legacy_freeze_baseline.json.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BASELINE = Path(__file__).resolve().parent / "legacy_freeze_baseline.json"

FROZEN = (
    "crates/ae-compiler/src/frontend/mir",
    "crates/ae-compiler/src/frontend/codegen",
    "crates/ae-compiler/src/frontend/interp",
    "crates/ae-compiler/src/runtime.c",
    "crates/ae-compiler/src/runtime_ex.c",
    "std",
)


def measure_path(path: Path) -> dict[str, int]:
    files = 0
    lines = 0
    if path.is_file():
        with path.open("rb") as handle:
            lines = sum(1 for _ in handle)
        return {"files": 1, "lines": lines}
    if not path.exists():
        return {"files": 0, "lines": 0}
    for child in path.rglob("*"):
        if child.is_file():
            files += 1
            with child.open("rb") as handle:
                lines += sum(1 for _ in handle)
    return {"files": files, "lines": lines}


def snapshot(root: Path = ROOT) -> dict[str, dict[str, int]]:
    return {rel: measure_path(root / rel) for rel in FROZEN}


def growth_errors(previous: dict, current: dict) -> list[str]:
    errors = []
    for rel in FROZEN:
        old = previous.get(rel)
        new = current.get(rel)
        if old is None:
            errors.append(f"{rel}: missing from freeze baseline")
            continue
        if new is None:
            errors.append(f"{rel}: missing from current snapshot")
            continue
        if new["files"] > old["files"]:
            errors.append(
                f"{rel}: file count grew from {old['files']} to {new['files']}"
            )
        if new["lines"] > old["lines"]:
            errors.append(
                f"{rel}: line count grew from {old['lines']} to {new['lines']}"
            )
    return errors


def load_baseline(path: Path = BASELINE) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--write-baseline",
        action="store_true",
        help="Record the current frozen-path sizes as the ceiling.",
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=ROOT,
        help="Repository root to measure.",
    )
    parser.add_argument(
        "--baseline",
        type=Path,
        default=BASELINE,
        help="Freeze ceiling JSON path.",
    )
    args = parser.parse_args(argv)
    current = snapshot(args.root)
    if args.write_baseline:
        args.baseline.write_text(
            json.dumps(current, indent=2, sort_keys=True) + "\n",
            encoding="utf-8",
            newline="\n",
        )
        print(f"wrote {args.baseline}")
        return 0
    if not args.baseline.is_file():
        print(f"missing freeze baseline: {args.baseline}", file=sys.stderr)
        return 2
    errors = growth_errors(load_baseline(args.baseline), current)
    if errors:
        print("legacy_freeze: FAIL")
        for error in errors:
            print(f"  - {error}")
        return 1
    print("legacy_freeze: PASS")
    for rel, stats in current.items():
        print(f"  {rel}: {stats['files']} files, {stats['lines']} lines")
    return 0


if __name__ == "__main__":
    sys.exit(main())
