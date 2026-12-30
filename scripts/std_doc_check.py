#!/usr/bin/env python3
"""Doc-comment gate for the stable std modules (1.0 documentation gate).

Every public item in the modules listed by `STABLE_MODULES` in
`scripts/api_diff.py` must carry a preceding `///` doc comment: `pub fn`,
`pub struct`, `pub enum`, `pub trait`, and public inherent methods (the
`pub fn` declarations inside an `impl` block). A plain `//` comment does not
count; `ae doc` renders only `///` blocks. Comments are the whole gate: the
check never changes code, and unstable/internal modules are out of scope.

Usage:
  python scripts/std_doc_check.py

Exit status is 1 when a stable public item lacks a doc comment; the missing
items are printed with their `file:line`.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# `python -I` (used by release_check.py) drops the script directory from
# sys.path, so add it explicitly before importing the stable-module list.
sys.path.insert(0, str(Path(__file__).resolve().parent))
from api_diff import STABLE_MODULES, physical_path  # noqa: E402

DECL = re.compile(
    r'^\s*pub\s+(?:(?:unsafe|extern\s+"C")\s+)?(fn|struct|enum|trait)\s+([A-Za-z_]\w*)'
)
IMPL_OPEN = re.compile(r"^\s*impl\s+([A-Za-z_]\w*)(?:\s*\[[^\]]*\])?\s*\{")


def brace_delta(line: str) -> int:
    """Count `{` minus `}`, ignoring string literals and `//` comments."""
    delta = 0
    in_string = False
    escaped = False
    index = 0
    while index < len(line):
        char = line[index]
        if in_string:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == '"':
                in_string = False
        elif char == '"':
            in_string = True
        elif char == "/" and line[index + 1 : index + 2] == "/":
            break
        elif char == "{":
            delta += 1
        elif char == "}":
            delta -= 1
        index += 1
    return delta


def public_items(text: str) -> list[tuple[int, str, str]]:
    """Return `(line, kind, name)` for every public declaration in `text`.

    A `pub fn` inside an inherent `impl` block is reported as a method; a
    trait impl's `fn` has no `pub`, so it is not part of the public surface.
    """
    items: list[tuple[int, str, str]] = []
    impl_depths: list[int] = []
    depth = 0
    for number, line in enumerate(text.splitlines(), 1):
        impl = IMPL_OPEN.match(line)
        if impl and " for " not in line:
            impl_depths.append(depth)
        declaration = DECL.match(line)
        if declaration:
            kind, name = declaration.group(1), declaration.group(2)
            if kind == "fn" and impl_depths:
                kind = "method"
            items.append((number, kind, name))
        depth += brace_delta(line)
        while impl_depths and depth <= impl_depths[-1]:
            impl_depths.pop()
    return items


def has_doc_comment(lines: list[str], declaration: int) -> bool:
    """Whether a `///` block sits above `lines[declaration]`.

    Blank lines and attributes (`#[...]`) between the block and the
    declaration are allowed; a plain `//` prose line inside the block is
    allowed, but the block must contain at least one `///` line.
    """
    index = declaration - 1
    while index >= 0:
        line = lines[index].strip()
        if line and not line.startswith("#["):
            break
        index -= 1
    found = False
    while index >= 0:
        line = lines[index].lstrip()
        if line.startswith("///"):
            found = True
        elif not line.startswith("//"):
            break
        index -= 1
    return found


def missing_items() -> tuple[int, list[tuple[str, int, str, str]]]:
    """Return the public-item count and the items without a doc comment."""
    total = 0
    missing: list[tuple[str, int, str, str]] = []
    seen: set[Path] = set()
    for relative in STABLE_MODULES:
        path = physical_path(relative)
        if path in seen:
            continue
        seen.add(path)
        if not path.is_file():
            raise SystemExit(f"std-doc-check: stable module is missing: {relative}")
        text = path.read_text(encoding="utf-8")
        lines = text.splitlines()
        for line, kind, name in public_items(text):
            total += 1
            if not has_doc_comment(lines, line - 1):
                missing.append((path.relative_to(ROOT).as_posix(), line, kind, name))
    return total, missing


def main() -> int:
    total, missing = missing_items()
    for relative, line, kind, name in missing:
        print(f"{relative}:{line}: {kind} {name} has no /// doc comment")
    if missing:
        print(
            f"std-doc-check: {len(missing)} of {total} public stable items "
            "lack a doc comment"
        )
        return 1
    print(f"std-doc-check: all {total} public stable items documented")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
