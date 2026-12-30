#!/usr/bin/env python3
"""Public std API snapshot and compatibility diff (1.0 release gate).

The 1.0 promise freezes the public signatures of the modules marked
`stable 1.0` in `docs/stabilization/std-api-review.md`. This tool snapshots
those signatures into a sorted text file and fails when a baseline item is
removed or its signature changes. Additive items are reported but allowed:
accepting new std items is not a breaking change (ADR-0248).

Usage:
  python scripts/api_diff.py --write          # refresh the baseline
  python scripts/api_diff.py --check          # release gate
  python scripts/api_diff.py --check --json   # machine-readable result
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_BASELINE = ROOT / "docs" / "stabilization" / "std-api-1.0.txt"
PATH_MAP = ROOT / "spec" / "std-path-map.txt"


def load_redirects() -> dict[str, str]:
    """Historical std path -> current target, per spec/std-path-map.txt.

    Consolidation moves modules; the stable-API promise is about symbols, not
    file locations, so the gate has to follow a module to where it now lives
    instead of declaring the API deleted.
    """
    redirects: dict[str, str] = {}
    if not PATH_MAP.is_file():
        return redirects
    for line in PATH_MAP.read_text(encoding="utf-8").splitlines():
        if "->" not in line or line.strip().startswith("#"):
            continue
        old, _, target = (part.strip() for part in line.partition("->"))
        if old and target:
            redirects[old] = target
    return redirects


def physical_path(relative: str) -> Path:
    """Resolve a stable module to the file that holds its API today."""
    direct = ROOT / relative
    if direct.is_file():
        return direct
    target = load_redirects().get(relative)
    if target:
        moved = ROOT / "std" / target
        if moved.is_file():
            return moved
    return direct

# The stable set from docs/stabilization/std-api-review.md. Keeping the list
# explicit makes the release gate small and deliberate; unstable/internal
# modules are free to change without tripping it.
STABLE_MODULES = [
    "std/alloc/allocator.ae",
    "std/alloc/bytes.ae",
    "std/alloc/set.ae",
    "std/alloc/deque.ae",
    "std/core/iter.ae",
    "std/core/time.ae",
    "std/core/utf8.ae",
    "std/core/parse.ae",
    "std/core/ini.ae",
    "std/net/tcp.ae",
    "std/net/udp.ae",
    "std/std/env.ae",
    "std/std/fs.ae",
    "std/std/path.ae",
    "std/std/process.ae",
    "std/std/io.ae",
    "std/std/io/reader.ae",
    "std/std/io/file_reader.ae",
    "std/std/io/writer.ae",
    "std/std/time.ae",
    "std/std/sync/arc.ae",
    "std/std/sync/chan.ae",
    "std/std/sync/mutex.ae",
    "std/std/sync/once.ae",
    "std/std/task/executor.ae",
    "std/std/task/pool.ae",
]

FN = re.compile(r'\bpub\s+(?:unsafe\s+|extern\s+"C"\s+)?fn\s+([A-Za-z_]\w*)\s*\(')
TYPE = re.compile(r'\bpub\s+(struct|enum|trait)\s+([A-Za-z_]\w*)')


def normalize(text: str) -> str:
    return re.sub(r"\s+", " ", text).strip()


def matching_paren(text: str, start: int) -> int:
    depth = 0
    for index in range(start, len(text)):
        if text[index] == "(":
            depth += 1
        elif text[index] == ")":
            depth -= 1
            if depth == 0:
                return index
    raise ValueError("unbalanced function signature")


def function_signature(text: str, start: int, open_paren: int) -> str:
    close = matching_paren(text, open_paren)
    suffix_end = close + 1
    while suffix_end < len(text) and text[suffix_end] not in "{;":
        suffix_end += 1
    signature = normalize(text[start:suffix_end])
    return signature.replace(" (", "(")


def snapshot() -> list[str]:
    items: list[str] = []
    for relative in STABLE_MODULES:
        # Label by the historical path so a pure move leaves the baseline intact;
        # only a real signature/symbol change may alter a baseline line.
        path = physical_path(relative)
        if not path.is_file():
            raise SystemExit(f"stable module is missing: {relative}")
        text = path.read_text(encoding="utf-8")
        for match in FN.finditer(text):
            open_paren = text.find("(", match.start())
            signature = function_signature(text, match.start(), open_paren)
            items.append(f"fn {relative}::{signature}")
        for match in TYPE.finditer(text):
            items.append(f"type {relative}::{match.group(1)}::{match.group(2)}")
    return sorted(set(items))


def read_baseline(path: Path) -> list[str]:
    return sorted(
        line.strip()
        for line in path.read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.startswith("#")
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--baseline", type=Path, default=DEFAULT_BASELINE)
    parser.add_argument("--write", action="store_true", help="write the current snapshot as the baseline")
    parser.add_argument("--check", action="store_true", help="fail when a baseline item is removed or changed")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()

    current = snapshot()
    if args.write:
        args.baseline.parent.mkdir(parents=True, exist_ok=True)
        header = "# ae 1.0 stable std API snapshot; refresh only for an additive change.\n"
        args.baseline.write_text(header + "\n".join(current) + "\n", encoding="utf-8")
        print(f"api-diff: wrote {len(current)} items to {args.baseline}")
        return 0

    if not args.baseline.is_file():
        print(f"api-diff: baseline missing: {args.baseline} (run --write)", file=sys.stderr)
        return 2
    baseline = read_baseline(args.baseline)
    baseline_set = set(baseline)
    current_set = set(current)
    removed = sorted(baseline_set - current_set)
    added = sorted(current_set - baseline_set)

    report = {
        "baseline_items": len(baseline),
        "current_items": len(current),
        "removed_or_changed": removed,
        "added": added,
    }
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(f"api-diff: baseline {len(baseline)} items, current {len(current)} items")
        if removed:
            print(f"REMOVED OR CHANGED ({len(removed)}):")
            for item in removed:
                print(f"  - {item}")
        if added:
            print(f"ADDED (allowed, {len(added)}):")
            for item in added:
                print(f"  + {item}")
        if not removed:
            print("api-diff: no removed or changed stable items")
    if args.check and removed:
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
