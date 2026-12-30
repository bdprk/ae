"""Hoist a type declaration above the first line that references it.

The `ae` compiler rejects a type used before its declaration in the same file
("unknown type 'X'"). Family merges cause this whenever a member carrying a type
lands below a member that names it.

Only types carry the constraint -- calling a later-defined function is legal --
so a general topological sort would reshuffle hundreds of items per module for
no benefit. This pass does the narrow thing:

  1. find each `struct`/`enum`/`trait` declaration,
  2. find the first non-comment line naming it,
  3. if that line precedes the declaration, move the declaration's block
     (its leading doc/attribute run through its closing brace) above the
     referencing item.

Everything else keeps its position, so diffs stay reviewable and `#[stable]`
item order is untouched. Repeats until no inversion remains.

Usage:
    python scripts/order_decls.py          # report only
    python scripts/order_decls.py --emit   # rewrite affected files
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EMIT = "--emit" in sys.argv

TYPE_DECL = re.compile(r"^(?:pub\s+)?(?:struct|enum|trait|union)\s+([A-Za-z_][A-Za-z0-9_]*)")
ANY_DECL = re.compile(r"^(?:pub\s+)?(?:fn|struct|enum|trait|union|type|const|static)\s+")
MAX_PASSES = 24


def is_comment(line):
    return line.lstrip().startswith("//")


def is_doc(line):
    s = line.lstrip()
    return s.startswith("//") or s.startswith("#[")


def decl_end(lines, i):
    """First index whose cumulative brace delta closes the declaration at `i`."""
    depth = lines[i].count("{") - lines[i].count("}")
    if depth <= 0 and "{" not in lines[i]:
        return i  # brace-less declaration, single line
    j = i
    while j + 1 < len(lines):
        j += 1
        depth += lines[j].count("{") - lines[j].count("}")
        if depth <= 0:
            return j
    return len(lines) - 1


def block_start(lines, i):
    """Walk up over a contiguous doc/attribute run."""
    j = i
    while j - 1 >= 0 and is_doc(lines[j - 1]) and not ANY_DECL.match(lines[j - 1]):
        j -= 1
    return j


def type_inversions(lines):
    """Return [(type_name, decl_start, decl_end, first_use_line)] for bad order."""
    out = []
    for i, line in enumerate(lines):
        m = TYPE_DECL.match(line)
        if not m:
            continue
        name = m.group(1)
        end = decl_end(lines, i)
        pat = re.compile(r"(?<![A-Za-z0-9_.])" + re.escape(name) + r"(?![A-Za-z0-9_])")
        use = next(
            (k for k in range(len(lines)) if k != i and not is_comment(lines[k]) and pat.search(lines[k])),
            None,
        )
        if use is not None and use < i:
            out.append((name, block_start(lines, i), end, use))
    return out


def enclosing_item_start(lines, use):
    """Start of the top-level item containing line `use`.

    Inserting at the reference line itself would splice a declaration into the
    middle of a field list, so walk up to the first column-0 line instead: that
    is the enclosing declaration, or the reference's own line when it is already
    top level.
    """
    j = use
    while j > 0 and lines[j - 1][:1].isspace():
        j -= 1
    return j


def hoist_once(lines):
    bad = type_inversions(lines)
    if not bad:
        return lines, 0
    name, start, end, use = bad[0]
    block = lines[start:end + 1]
    rest = lines[:start] + lines[end + 1:]
    # `start > use` by definition, so removing the block never shifts `use`.
    insert_at = enclosing_item_start(lines, use)
    lines = rest[:insert_at] + block + [""] + rest[insert_at:]
    return lines, 1


def fix_file(path):
    text = path.read_text(encoding="utf-8")
    lines = text.split("\n")
    moves = 0
    for _ in range(MAX_PASSES):
        lines, step = hoist_once(lines)
        moves += step
        if not step:
            break
    if moves and "\n".join(lines) != text:
        if EMIT:
            path.write_text("\n".join(lines), encoding="utf-8")
    return moves


def main():
    total = files = 0
    for path in sorted((ROOT / "std").rglob("*.ae")):
        moves = fix_file(path)
        if moves:
            files += 1
            total += moves
            print(f"{path.relative_to(ROOT).as_posix()}: {moves} hoist(s)")
    print(f"\n{'hoisted' if EMIT else 'needs hoisting'} {total} type(s) in {files} module(s)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
