"""Disambiguate a top-level std symbol so two modules can be merged.

Phase 5.1 merges modules that grew apart. Some pairs grew the *same* public name
with different signatures (`core/url.ae::url_query_get(&Url)` vs
`std/url.ae::url_query_get(&string)`), and concatenating them would silently
shadow one definition with the other. The `#[stable]` side keeps its spelling;
the unannotated side is renamed here and every in-repo caller rewritten.

Frozen Edition 2026 fixtures are never edited by hand, and a symbol rename is
more invasive than an import rewrite, so a frozen reference is a hard error:
split the modules instead.

Usage:
    python scripts/rename_symbol.py --list                 # show the plan table
    python scripts/rename_symbol.py                        # dry run
    python scripts/rename_symbol.py --apply                # rewrite the tree
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
STD = ROOT / "std"
SEARCH_DIRS = ["std", "tests", "examples", "selfhost", "docs", "packages", "crates"]
FROZEN_DIRS = ("tests/editions/",)

# (module, old name, new name). Module paths are std-relative.
RENAMES: list[tuple[str, str, str]] = [
    ("core/ip.ae", "ipv4_is_loopback", "ipv4_addr_is_loopback"),
    ("core/url.ae", "url_query_get", "url_struct_query_get"),
    ("core/semver.ae", "SemVer", "SemVerStrict"),
    ("core/semver.ae", "semver_parse", "semver_parse_strict"),
    ("core/version.ae", "SemVer", "VersionSpec"),
    ("core/glob.ae", "glob_match", "glob_pattern_match"),
    ("std/cli_args.ae", "has_flag", "args_has_flag"),
]

# Column 0 only: an indented `fn` is a trait/impl method and is not the item
# being renamed.
DECL = re.compile(r"^(?:pub\s+)?(?:fn|const|struct|enum|union|trait|type)\s+(\w+)")
USE = re.compile(r'^\s*use\s+"([^"]+)"\s*;')


def corpus_files() -> list[Path]:
    out: list[Path] = []
    for name in SEARCH_DIRS:
        base = ROOT / name
        if base.is_dir():
            out.extend(p for p in sorted(base.rglob("*.ae")))
    return out


def declares(text: str, name: str) -> bool:
    return any(DECL.match(line) and DECL.match(line).group(1) == name
               for line in text.splitlines())


def importers_of(module_rel: str) -> list[Path]:
    """Files whose `use` literal resolves to std/<module_rel> (any addressing style)."""
    needle = f"std/{module_rel}"
    hits = []
    for path in corpus_files():
        rel = path.relative_to(ROOT).as_posix()
        if rel == f"std/{module_rel}":
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue
        if any(m.group(1).endswith(needle) for m in USE.finditer(text)):
            hits.append(path)
    return hits


def apply_rename(module_rel: str, old: str, new: str, apply: bool) -> tuple[int, int, list[str]]:
    """Rename `old` -> `new` in the module and its importers.

    Returns (module_hits, caller_hits, frozen_conflicts).
    """
    pattern = re.compile(rf"\b{re.escape(old)}\b")
    frozen: list[str] = []
    module_path = STD / module_rel
    module_text = module_path.read_text(encoding="utf-8")
    if not declares(module_text, old):
        raise SystemExit(f"std/{module_rel} does not declare `{old}` at top level")
    if apply:
        module_path.write_text(pattern.sub(new, module_text), encoding="utf-8", newline="\n")
    module_hits = len(pattern.findall(module_text))

    caller_hits = 0
    for path in importers_of(module_rel):
        rel = path.relative_to(ROOT).as_posix()
        text = path.read_text(encoding="utf-8")
        count = len(pattern.findall(text))
        if not count:
            continue
        if rel.startswith(FROZEN_DIRS):
            frozen.append(f"{rel}: {count} reference(s) to `{old}`")
            continue
        if apply:
            path.write_text(pattern.sub(new, text), encoding="utf-8", newline="\n")
        caller_hits += count
    return module_hits, caller_hits, frozen


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--apply", action="store_true")
    parser.add_argument("--list", action="store_true", help="print the plan and exit")
    args = parser.parse_args()

    if args.list:
        for module_rel, old, new in RENAMES:
            print(f"std/{module_rel}: {old} -> {new}")
        return 0

    failures = 0
    for module_rel, old, new in RENAMES:
        try:
            module_hits, caller_hits, frozen = apply_rename(module_rel, old, new, args.apply)
        except SystemExit as exc:
            print(f"FAIL std/{module_rel}: {exc}")
            failures += 1
            continue
        if frozen:
            print(f"FAIL std/{module_rel}: `{old}` -> `{new}` blocked by frozen sources:")
            for line in frozen:
                print(f"       {line}")
            failures += 1
            continue
        verb = "renamed" if args.apply else "would rename"
        print(f"OK   std/{module_rel}: {old} -> {new} "
              f"({verb}: {module_hits} in module, {caller_hits} in callers)")
    if not args.apply:
        print("\ndry run only; re-run with --apply")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())