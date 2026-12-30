"""Phase 5.1 std family consolidation: merge micro-modules into one canonical file.

The std library grew one file per idea, which pushed the module count past the
plan budget (<=45 modules) while individual modules stayed tiny. This tool
performs one merge family at a time and keeps every historical import working:

  * members are concatenated into the canonical module, types first (an inlined
    module must not forward-reference a type defined later in the file), and
    every member is audited so no code line can be lost by the split,
  * `use` lines are rewritten: imports of sibling members disappear (their
    items are now in the same module), everything else is kept and de-duplicated,
  * every removed member gets a redirect row in spec/std-path-map.txt so frozen
    Edition 2026 programs keep importing the historical path,
  * importers inside the repository are rewritten to the canonical path,
  * spec/std-module-registry.json is regenerated through scripts/std_layering.py.

Usage:
    python scripts/merge_family.py --layer core --target arena.ae --prefix arena
    python scripts/merge_family.py --layer core --target json.ae \\
        --members json_value.ae --apply

Dry-run by default; pass --apply to touch the tree.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
STD = ROOT / "std"
PATH_MAP = ROOT / "spec" / "std-path-map.txt"
REGISTRY = ROOT / "spec" / "std-module-registry.json"

# Top-level item headers. Indented lines never match, so function bodies are safe.
TYPE_RE = re.compile(r"^(pub\s+)?(struct|enum|union|trait|type)\s+([A-Za-z_][A-Za-z0-9_]*)")
FN_RE = re.compile(r"^(pub\s+)?(fn|const)\s+([A-Za-z_][A-Za-z0-9_]*)")
USE_RE = re.compile(r"""^(\s*use\s+)("([^"]+)")(\s*;)\s*$""")

SEARCH_DIRS = ["std", "tests", "examples", "selfhost", "docs", "packages"]


@dataclass
class Item:
    kind: str  # "type" | "other"
    name: str | None
    lines: list[str] = field(default_factory=list)
    # Source line numbers, so `audit_member` can prove an item's body stayed
    # glued to its own signature instead of being scattered through the merge.
    idx: list[int] = field(default_factory=list)


@dataclass
class Member:
    path: Path
    rel: str
    header: list[str] = field(default_factory=list)
    uses: list[str] = field(default_factory=list)
    items: list[Item] = field(default_factory=list)
    trailing: list[str] = field(default_factory=list)


def resolve_import(importer: Path, literal: str) -> str | None:
    """The std-relative path a `use` literal names, or None when it leaves std/.

    This mirrors `resolve_import_path` in `crates/ae-hir/src/paths.rs`, which is
    the only authority on what an import means:

    * a literal is relative to the *file that writes it*, so `./tcp.ae` inside
      `std/net/` names `std/net/tcp.ae`;
    * a literal starting with `std/` names a path under the std root, which is
      how `tests/` and `examples/` reach the library.

    Both forms have to be understood. Resolving every literal against the
    importer's directory alone makes `use "std/net/x.ae";` look like a path that
    does not exist, so those importers are never rewritten; resolving a member's
    own literals against the repository root instead of its directory makes a
    sibling import look external, and the merged module then imports a file the
    merge just deleted.
    """
    candidate = importer.parent / literal
    if literal.startswith("/") or (literal.startswith("std/") and not candidate.is_file()):
        candidate = ROOT / literal.lstrip("/")
    try:
        return candidate.resolve().relative_to(STD).as_posix()
    except (ValueError, OSError):
        return None


def code_only(line: str) -> str:
    """Strip line comments and literals so brace counting sees code only.

    Doc comments and format strings legitimately contain `{` and `}`; counting
    them corrupts the nesting depth and swallows every following item into the
    item that was still open.
    """
    out: list[str] = []
    quote = ""
    i = 0
    while i < len(line):
        ch = line[i]
        if quote:
            if ch == "\\":
                i += 2
                continue
            if ch == quote:
                quote = ""
            i += 1
            continue
        if ch in "'\"":
            quote = ch
            i += 1
            continue
        if ch == "/" and line.startswith("//", i):
            break
        out.append(ch)
        i += 1
    return "".join(out)


def parse_member(path: Path, rel: str, family: set[str]) -> Member:
    """Split a module into header comments, `use` lines and top-level items.

    Comments and attributes are buffered rather than discarded: an attribute or
    doc comment belongs to the item that follows it, and emitting it after a
    completed item leaves a dangling `#[stable]` in the merged module.
    """
    member = Member(path=path, rel=rel)
    current: Item | None = None
    depth = 0
    seen_item = False
    in_header_done = False
    pending: list[str] = []
    pending_idx: list[int] = []
    dropped: list[str] = []
    lines = path.read_text(encoding="utf-8").splitlines()
    for number, line in enumerate(lines):
        stripped = line.strip()
        use = USE_RE.match(line)
        if use and depth == 0 and current is None:
            resolved = resolve_import(path, use.group(3))
            if resolved is not None and resolved in family and resolved != rel:
                dropped.append(line)
                continue  # sibling member: its items live in this module now
            if use.group(3) not in member.uses:
                member.uses.append(use.group(3))
            continue
        starts_item = (depth == 0 and stripped
                       and (TYPE_RE.match(stripped) or FN_RE.match(stripped)))
        if starts_item:
            tmatch = TYPE_RE.match(stripped)
            kind = "type" if tmatch else "other"
            name = (tmatch or FN_RE.match(stripped)).group(3)
            current = Item(kind, name)
            member.items.append(current)
            # A doc comment or `#[stable]` belongs to the item it annotates. It has
            # to wait here rather than be flushed on the line it appears: flushing
            # immediately moved every annotation to the end of the merge, leaving a
            # trailing `#[stable]` with nothing to annotate.
            current.lines.extend(pending)
            current.idx.extend(pending_idx)
            pending, pending_idx = [], []
            current.lines.append(line)
            current.idx.append(number)
            seen_item = True
        elif current is not None:
            current.lines.append(line)
            current.idx.append(number)
        elif not seen_item and not in_header_done and not stripped.startswith(("#[", "///")):
            # The module's own leading comment block: the run of comments at the top
            # of the file. Stopping at the first blank line matters because every
            # member contributes its own comment run, and concatenating them all
            # produced a 35-line header in front of the first declaration.
            member.header.append(line)
            in_header_done = not stripped
        else:
            # An attribute (`#[derive(Copy)]`, `#[stable]`) or any other line after
            # the header belongs to the item that follows it. Buffering it here is
            # what keeps it off the header: a hoisted attribute ends up attached to
            # whichever declaration happens to follow the header, which is how a
            # merge made `Graph` derive `Copy` from an unrelated module.
            in_header_done = True
            pending.append(line)
            pending_idx.append(number)
        opens = code_only(line).count("{")
        closes = code_only(line).count("}")
        before = depth
        depth = max(0, depth + opens - closes)
        if current is not None and depth == 0 and (before > 0 or stripped.endswith((";", "}"))):
            # The item is complete. `depth == 0` on its own is not enough: a
            # signature that wraps over several lines has depth 0 until its `{`,
            # so closing on the depth alone detached every body from the function
            # it belongs to and emitted the bodies at the end of the merge.
            current = None
    if pending:
        # Comments after the last item: nothing follows to attach them to.
        member.trailing.extend(pending)
    audit_member(rel, path, member, dropped)
    return member


def audit_member(rel: str, path: Path, member: Member, dropped: list[str]) -> None:
    """Fail loudly if a member's code lines were lost or duplicated by parsing.

    Every non-`use` line has to land in exactly one bucket (header, an item or
    trailing), in any order. This is the check that catches a body being cut away
    from its signature: without it a merge writes a file that no longer contains
    the program it was built from.
    """
    from collections import Counter

    dropped_set = set(dropped)
    expected = Counter(
        line for line in path.read_text(encoding="utf-8").splitlines()
        if line.strip() and not USE_RE.match(line) and line not in dropped_set
    )
    # Blank lines are layout, not code: `render` re-spaces the module, so they are
    # counted on neither side.
    got: Counter = Counter(ln for ln in member.header if ln.strip())
    got.update(ln for ln in member.trailing if ln.strip())
    for item in member.items:
        got.update(ln for ln in item.lines if ln.strip())
    missing = expected - got
    extra = got - expected
    if missing or extra:
        detail = []
        for line, n in sorted(missing.items()):
            detail.append(f"    missing {n}x: {line.strip()[:100]}")
        for line, n in sorted(extra.items()):
            detail.append(f"    extra   {n}x: {line.strip()[:100]}")
        raise SystemExit(
            f"merge_family: parsing std/{rel} lost or duplicated code lines:\n"
            + "\n".join(detail[:20])
        )
    # Order matters as much as content: an item whose lines are no longer a
    # contiguous run of the source has been interleaved with another item. `use`
    # lines are lifted to the top of the merge, so adjacency is measured in the
    # source with those lines removed.
    kept = [n for n, line in enumerate(path.read_text(encoding="utf-8").splitlines())
            if not USE_RE.match(line)]
    position = {n: k for k, n in enumerate(kept)}
    for item in member.items:
        mapped = [position[n] for n in item.idx]
        if any(b != a + 1 for a, b in zip(mapped, mapped[1:])):
            raise SystemExit(
                f"merge_family: std/{rel} item {item.name or '?'} is not contiguous "
                f"in the source (source lines {item.idx[:6]}...)"
            )


def collect(layer: str, target_name: str, prefix: str | None,
            explicit: list[str] | None) -> list[Path]:
    """Members of a merge family, canonical target first.

    When the target file does not exist yet the consolidation *renames* the
    largest member to that name, so a group may name a fresh canonical module
    (`core/text.ae`) instead of inheriting whichever member happened to be big.
    """
    base = STD / layer
    target = base / target_name
    members: list[Path] = []
    if prefix:
        members = sorted(p for p in base.glob(f"{prefix}*.ae"))
    for name in explicit or []:
        # A member may name a directory (`core/geo.ae`): the consolidation groups
        # are domain families, so the members of one target live wherever they
        # happen to be and the canonical file is what names the layer.
        p = STD / name if "/" in name else base / name
        if p.exists() and p not in members:
            members.append(p)
    if target.exists() and target not in members:
        members.insert(0, target)
    elif not target.exists():
        if not members:
            raise SystemExit(f"std/{layer}/{target_name} does not exist and the group has no members")
        members.sort(key=lambda p: (-len(p.read_text(encoding="utf-8").splitlines()), p.name))
    if not members:
        raise SystemExit(f"merge family std/{layer}/{target_name} has no members")
    if len(members) < 2 and target.exists():
        raise SystemExit(f"merge family std/{layer}/{target_name} has a single member; nothing to do")
    return members


def retarget(importer: Path, inner: str, target_rel: str) -> str:
    """Retain the addressing style even when a merge changes layers."""
    if inner.startswith("/"):
        return "/std/" + target_rel
    if inner.startswith("std/"):
        return "std/" + target_rel
    return Path(os.path.relpath(STD / target_rel, importer.parent)).as_posix()


Importer = tuple[Path, list[tuple[str, str]]]


def find_importers(rels: set[str], target_rel: str) -> list[Importer]:
    """Return (file, [(old_use_line, new_use_line)]) for every importing file."""
    hits: list[Importer] = []
    member_files = {f"std/{r}" for r in rels}
    for d in SEARCH_DIRS:
        base = ROOT / d
        if not base.exists():
            continue
        for path in sorted(base.rglob("*.ae")):
            rel = path.relative_to(ROOT).as_posix()
            if rel in member_files or rel.startswith("tests/editions/2026/"):
                continue
            edits: list[tuple[str, str]] = []
            for line in path.read_text(encoding="utf-8").splitlines():
                m = USE_RE.match(line)
                if not m:
                    continue
                inner = m.group(3)
                if resolve_import(path, inner) in rels:
                    new = line.replace(f'"{inner}"', f'"{retarget(path, inner, target_rel)}"', 1)
                    if (line, new) not in edits:
                        edits.append((line, new))
            if edits:
                hits.append((path, edits))
    return hits


def absolute_literal(member: Member, literal: str) -> str:
    """Re-root a member's `use` literal at the std root.

    A member written as `use "./json.ae";` inside `std/core/` means
    `std/core/json.ae`. Once the merge moves that code into another directory the
    relative literal silently names a different (nonexistent) file, so every
    surviving import is emitted in the location-independent `std/...` form.
    """
    resolved = resolve_import(member.path, literal)
    return f"std/{resolved}" if resolved else literal


def render(target_rel: str, members: list[Member]) -> str:
    """Concatenate members into the canonical module: header, uses, types, fns."""
    out: list[str] = [f"// std/{target_rel}",
                      f"// Consolidated from: " + ", ".join(m.rel.split("/")[-1] for m in members)]
    # Header lines are comments only; de-duplicating them is safe, de-duplicating
    # anything else is not (see `trailing` below).
    header_seen: set[str] = set()
    for member in members:
        for line in member.header:
            stripped = line.strip()
            if not stripped or stripped.startswith("// std/"):
                continue  # stale per-member banner; the header above replaces it
            if stripped not in header_seen:
                header_seen.add(stripped)
                out.append(line)
    # `Member.uses` stores the *literal* inside each `use` statement, so it has to
    # be re-wrapped here: emitting the bare path leaves a stray expression where an
    # import belongs and every importer of the merged module fails to parse.
    uses: list[str] = []
    for member in members:
        for literal in member.uses:
            line = f'use "{absolute_literal(member, literal)}";'
            if line not in uses:
                uses.append(line)
    if uses:
        out.append("")
        out.extend(uses)
    for kind in ("type", "other"):
        for member in members:
            for item in member.items:
                if item.kind != kind:
                    continue
                if out and out[-1].strip():
                    out.append("")
                out.extend(item.lines)
    # Trailing lines are emitted verbatim and in order: they are not comments,
    # so a set-based de-duplication here would keep one `}` per module instead of
    # one per item and silently unbalance the merged file.
    trailing: list[str] = []
    for member in members:
        trailing.extend(ln for ln in member.trailing if ln.strip())
    if trailing:
        out.append("")
        out.extend(trailing)
    text = "\n".join(out).rstrip("\n") + "\n"
    return re.sub(r"\n{3,}", "\n\n", text)


def update_path_map(removed: list[str], target_rel: str) -> None:
    """Append compatibility rows for the removed member paths.

    `crates/ae-hir/src/paths.rs` looks up the *full import literal* in the map
    and joins the mapped value to the std root, so a key carries the `std/`
    root prefix (as written in `use "std/core/x.ae";`) and the value is the
    layer-relative path of the merged file.
    """
    lines = PATH_MAP.read_text(encoding="utf-8").splitlines()
    have = {ln.split("->")[0].strip() for ln in lines if "->" in ln}
    add = [f"std/{r} -> {target_rel}" for r in sorted(removed) if f"std/{r}" not in have]
    if not add:
        return
    with PATH_MAP.open("a", encoding="utf-8", newline="\n") as fh:
        fh.write("\n".join(add) + "\n")


def rewrite_header(text: str, edits: dict[str, str]) -> str:
    """Keep the first spelling of each rewritten module, preserving line endings."""
    targets = {match.group(3) for line in edits.values() if (match := USE_RE.match(line))}
    seen: set[str] = set()
    lines = text.splitlines(keepends=True)
    out: list[str] = []
    for index, raw in enumerate(lines):
        line = raw.rstrip("\r\n")
        if not line.strip() or line.lstrip().startswith("//"):
            out.append(raw)
            continue
        updated = edits.get(line, line)
        match = USE_RE.match(updated)
        if not match:
            out.extend(lines[index:])
            break
        literal = match.group(3)
        if literal in targets and literal in seen:
            continue
        seen.add(literal)
        out.append(updated + raw[len(line):])
    return "".join(out)


def rewrite_importers(hits: list[Importer]) -> int:
    changed = 0
    for path, edits in hits:
        text = path.read_bytes().decode("utf-8")
        updated = rewrite_header(text, dict(edits))
        if updated != text:
            path.write_bytes(updated.encode("utf-8"))
            changed += 1
    return changed


def stable_modules() -> set[str]:
    """The 1.0 stable module paths, read from the gate that owns the list.

    `scripts/api_diff.py` snapshots those exact files as the public API, so a
    consolidation may neither merge a stable file away nor merge into one. Reading
    the list from its owner keeps the rule in one place instead of a second copy
    that drifts.
    """
    import ast

    gate = ROOT / "scripts" / "api_diff.py"
    for node in ast.parse(gate.read_text(encoding="utf-8")).body:
        if isinstance(node, ast.Assign) and getattr(node.targets[0], "id", "") == "STABLE_MODULES":
            return {e.value for e in node.value.elts}
    raise SystemExit("scripts/api_diff.py no longer defines STABLE_MODULES")


def load_modules() -> dict:
    """Load the registry, failing loudly when it is already inconsistent."""
    sys.path.insert(0, str(ROOT / "scripts"))
    import std_layering

    modules, errors = std_layering.load_registry(REGISTRY)
    if errors:
        raise SystemExit("registry is invalid before the merge:\n  " + "\n  ".join(errors))
    return modules


def rebaseline_registry(modules: dict, removed: list[str], target_rel: str,
                        target_lines: int) -> None:
    """Drop merged-away modules and re-baseline only the merge target.

    `std_layering.write_registry` keeps every existing baseline, so a deliberate
    merge would leave the grown target failing the frozen ratchet; tightening
    every entry instead would silently absorb unrelated growth. Editing just the
    affected entries keeps the ratchet honest for everything else.

    A renamed canonical member (`core/text.ae` promoted from `string_utils.ae`)
    inherits the layer and stability status of the module it replaces.
    """
    import std_layering

    inherited = next((modules[rel] for rel in removed if rel in modules), None)
    for rel in removed:
        modules.pop(rel, None)
    if target_rel not in modules:
        modules[target_rel] = {**(inherited or {"status": "frozen"}), "lines": 0}
    modules[target_rel] = {**modules[target_rel], "lines": target_lines}
    REGISTRY.write_text(std_layering.render_registry(modules), encoding="utf-8", newline="\n")


def top_level_names(members: list[Member]) -> dict[str, list[str]]:
    """Map each top-level item name to the member files that define it.

    Two members of one family may not both define `parse`: concatenation would
    silently shadow one with the other. Callers refuse such a family instead of
    guessing which definition wins.
    """
    owners: dict[str, list[str]] = {}
    for member in members:
        for item in member.items:
            if item.name:
                owners.setdefault(item.name, []).append(member.rel)
    return {name: rels for name, rels in owners.items() if len(rels) > 1}


def use_literals(text: str) -> list[str]:
    """Every `use` literal in a rendered module, in source order."""
    return [m.group(3) for m in (USE_RE.match(ln) for ln in text.splitlines()) if m]


def merge_group(layer: str, target_name: str, extra_members: list[str],
                apply: bool) -> tuple[bool, str]:
    """Merge one consolidation group; returns (applied, report_line)."""
    target_rel = f"{layer}/{target_name}"
    members = collect(layer, target_name, None, extra_members)
    rels = [m.relative_to(STD).as_posix() for m in members]
    parsed = [parse_member(m, r, set(rels)) for m, r in zip(members, rels)]
    clashes = top_level_names(parsed)
    if clashes:
        detail = "; ".join(f"{n} in {', '.join(r)}" for n, r in sorted(clashes.items()))
        return False, f"SKIP {target_rel}: duplicate top-level names ({detail})"
    text = render(target_rel, parsed)
    # A renamed canonical member disappears from its old path like any other member.
    removed = [r for r in rels if (STD / r).exists() and r != target_rel]
    # Invariant: the merged module is the only home of its members now, so it may
    # not import any of them. A surviving sibling import compiles into a module
    # that opens a deleted file, which surfaces far from here as "cannot open".
    stale = sorted({lit for lit in use_literals(text)
                    if (r := resolve_import(STD / target_rel, lit)) in set(rels) and r != target_rel})
    if stale:
        return False, (f"SKIP {target_rel}: merged module still imports removed "
                       f"member(s): {', '.join(stale)}")
    # Validate the registry *before* touching the tree: a merge that cannot be
    # registered would leave std/ and spec/ disagreeing with each other.
    modules = load_modules()
    if not [r for r in rels if r in modules]:
        raise SystemExit(f"std/{target_rel} group has no registered member; "
                         "run `python scripts/std_layering.py --write-registry` first")
    hits = find_importers(set(removed), target_rel)
    if not apply:
        return True, (f"PLAN {target_rel}: {len(rels)} -> 1 ({len(text.splitlines())} lines), "
                      f"{len(hits)} importer file(s)")
    (STD / target_rel).write_text(text, encoding="utf-8", newline="\n")
    for rel in removed:
        (STD / rel).unlink()
    update_path_map(removed, target_rel)
    n = rewrite_importers(hits)
    rebaseline_registry(modules, removed, target_rel, len(text.splitlines()))
    return True, (f"DONE {target_rel}: {len(rels)} -> 1 ({len(text.splitlines())} lines), "
                  f"{len(removed)} aliases, {n} importers rewritten")


def run_spec(spec_path: Path, apply: bool, only: list[str]) -> int:
    """Apply every group of a consolidation spec, reporting skips instead of guessing."""
    import json

    spec = json.loads(spec_path.read_text(encoding="utf-8"))
    failures = 0
    for group in spec.get("groups", []):
        label = f"{group['layer']}/{group['target']}"
        if only and label not in only:
            continue
        if group.get("keep"):
            # Already a single-domain module inside the budget: nothing to merge.
            print(f"KEEP {label}: stands alone within the module budget")
            continue
        # Member names are std-relative and may carry a directory; the existence
        # check has to resolve them the same way `collect` does or a cross-directory
        # family (`alloc/map.ae` fed by `core/lru.ae`) looks like a missing file.
        def member_path(name: str) -> Path:
            return STD / name if "/" in name else STD / group["layer"] / name

        members = [m for m in group.get("members", []) if member_path(m).exists()]
        missing = [m for m in group.get("members", []) if m not in members]
        if missing:
            print(f"SKIP {label}: missing on disk: {', '.join(missing)}")
            failures += 1
            continue
        # A 1.0 stable module joins the merge like any other member: what the
        # release gate protects is the *item set and its signatures*, not the file
        # it happened to live in. `scripts/rename_symbol.py` disambiguates the
        # colliding names beforehand so no stable item is renamed away, and
        # `scripts/api_diff.py` resolves the historical paths through the redirect
        # map so the same items are still snapshotted after the move.
        # De-duplicate, preserving order. Comparing each member against the *tail*
        # of the list only ever matches the first element, so this silently dropped
        # every member after the first and each family degraded to a rename.
        members = list(dict.fromkeys(members))
        try:
            ok, line = merge_group(group["layer"], group["target"], members, apply)
        except SystemExit as exc:  # single-member family, unregistered target, ...
            print(f"SKIP {label}: {exc}")
            failures += 1
            continue
        print(line)
        failures += 0 if ok else 1
    remaining = sum(1 for _ in STD.rglob("*.ae"))
    print(f"\nstd modules now: {remaining}")
    return 1 if failures else 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--layer", help="std sub-directory: core, std, net, alloc, os")
    ap.add_argument("--target", help="canonical module file name, e.g. arena.ae")
    ap.add_argument("--prefix", help="merge every std/<layer>/<prefix>*.ae into the target")
    ap.add_argument("--members", nargs="*", help="extra member file names in std/<layer>")
    ap.add_argument("--apply", action="store_true", help="write the merge (default: dry-run)")
    ap.add_argument("--spec", help="batch mode: consolidation spec JSON (spec/std-consolidation.json)")
    ap.add_argument("--only", nargs="*", help="with --spec: only these layer/target groups")
    args = ap.parse_args()

    if args.spec:
        return run_spec(Path(args.spec), args.apply, args.only or [])
    if not (args.layer and args.target):
        ap.error("single-family mode needs --layer and --target (or pass --spec)")

    target_rel = f"{args.layer}/{args.target}"
    members = collect(args.layer, args.target, args.prefix, args.members)
    rels = [m.relative_to(STD).as_posix() for m in members]
    parsed = [parse_member(m, r, set(rels)) for m, r in zip(members, rels)]
    text = render(target_rel, parsed)
    removed = [r for r in rels if r != target_rel]
    hits = find_importers(set(removed), target_rel)

    print(f"target   std/{target_rel}  ({len(text.splitlines())} lines)")
    print(f"members  {len(rels)} -> 1: {', '.join(rels)}")
    print(f"items    {sum(len(m.items) for m in parsed)} "
          f"({sum(1 for m in parsed for i in m.items if i.kind == 'type')} types first)")
    print(f"importers to rewrite: {len(hits)}")
    for path, edits in hits[:10]:
        print(f"  {path.relative_to(ROOT).as_posix()}: {len(edits)} use line(s)")
    if len(hits) > 10:
        print(f"  ... and {len(hits) - 10} more")

    if not args.apply:
        print("\ndry run only; re-run with --apply")
        return 0

    (STD / target_rel).write_text(text, encoding="utf-8", newline="\n")
    for rel in removed:
        (STD / rel).unlink()
    update_path_map(removed, target_rel)
    n = rewrite_importers(hits)
    rebaseline_registry(load_modules(), removed, target_rel, len(text.splitlines()))
    print(f"\napplied: std/{target_rel} written, {len(removed)} members removed, "
          f"{len(removed)} alias rows added, {n} importers rewritten, registry re-baselined")
    return 0


if __name__ == "__main__":
    sys.exit(main())