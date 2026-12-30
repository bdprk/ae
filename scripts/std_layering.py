"""Standard-library governance gates.

Three checks live here and share one CI entry point:

1. **Layering** — every ``use "..."`` inside ``std/`` resolves and only points
   down the layer stack (``core`` -> ``alloc`` -> ``std``/``os``/``net``).
2. **Module registry** — every ``std/**/*.ae`` module is registered in
   ``spec/std-module-registry.json`` with its layer, stability status, and a
   frozen line baseline (roadmap §6.3 "标准库白名单门禁"). Unregistered
   micro-files, stale entries, and growth of ``frozen`` modules are violations;
   the registry doubles as the auditable inventory for the Phase 5 std
   convergence (478 files -> ~38 modules).

3. **Import compatibility** — historical imports redirect once to a current
   module and cannot shadow a physical file.

Usage:
    python scripts/std_layering.py                 # run all gates
    python scripts/std_layering.py --write-registry  # sync registry (preserves
                                                    #   statuses and baselines)
    python scripts/std_layering.py --write-registry --tighten
                                                    # also re-baseline line counts
"""

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Tuple

ROOT = Path(__file__).resolve().parent.parent
STD = ROOT / "std"
REGISTRY_RELPATH = "spec/std-module-registry.json"

USE = re.compile(r'^\s*use\s+"([^"]+)"\s*;')

# Compiler models may use allocation helpers. Hosted modules sit above them.
LAYERS = {"core": 0, "alloc": 1, "compiler": 2, "std": 3, "os": 3, "net": 3}
DEFAULT_RANK = LAYERS["std"]

# Stability statuses (roadmap §6.2 R5). `frozen` modules may only shrink;
# `stable`/`deprecated` modules evolve under normal review.
VALID_STATUSES = ("frozen", "stable", "deprecated")
SCHEMA_VERSION = 1

# Phase 5.1 budget (roadmap: std <= 45 modules). The count is a ratchet that only
# moves down: a new module needs a deliberate registry entry and a review, which
# is what stops the one-idea-per-file growth this phase removed.
MODULE_BUDGET = 45


def layer_of(relative: Path) -> int:
    """Rank of a std file from its path below std/ (its first directory)."""
    parts = relative.parts
    if len(parts) >= 2:
        return LAYERS.get(parts[0], DEFAULT_RANK)
    return DEFAULT_RANK


def layer_name(relative: Path) -> str:
    """Registry layer name for a std file (its first directory below std/)."""
    parts = relative.parts
    if len(parts) >= 2 and parts[0] in LAYERS:
        return parts[0]
    return "std"


def count_lines(path: Path) -> int:
    return len(path.read_text(encoding="utf-8", errors="replace").splitlines())


def iter_std_files(std_root: Path) -> List[Path]:
    """Every .ae module under std/, sorted by relative posix path."""
    return sorted(std_root.rglob("*.ae"), key=lambda p: p.relative_to(std_root).as_posix())


def header_uses(source: str):
    for line in source.split("\n"):
        match = USE.match(line)
        if match:
            yield match.group(1)


def check(std_root: Path = STD) -> List[str]:
    """Return every layering violation as a human-readable line."""
    std_root = std_root.resolve()
    violations = []
    files = sorted(std_root.rglob("*.ae"))
    if len(files) > MODULE_BUDGET:
        violations.append(
            f"std/ holds {len(files)} modules; the Phase 5.1 budget is {MODULE_BUDGET}. "
            f"Merge into an existing domain family with "
            f"`python scripts/merge_family.py --spec spec/std-consolidation.json --apply` "
            f"rather than adding a micro-module."
        )
    for file in files:
        relative = file.relative_to(std_root)
        source = file.read_text(encoding="utf-8")
        for use_path in header_uses(source):
            target = (file.parent / use_path).resolve()
            if not target.exists():
                violations.append(f"{relative}: use \"{use_path}\" does not resolve")
                continue
            if not target.is_relative_to(std_root):
                violations.append(f'{relative}: use "{use_path}" escapes the std tree')
                continue
            imported_relative = target.relative_to(std_root)
            if layer_of(relative) < layer_of(imported_relative):
                violations.append(
                    f"{relative}: {relative.parts[0]} imports higher layer "
                    f"{imported_relative.as_posix()}"
                )
    return violations


def build_registry(std_root: Path = STD) -> Dict[str, Dict[str, object]]:
    """Registry contents for the current tree: every module frozen at its
    current line count. Used to bootstrap or re-sync the registry file."""
    std_root = std_root.resolve()
    modules: Dict[str, Dict[str, object]] = {}
    for file in iter_std_files(std_root):
        rel = file.relative_to(std_root).as_posix()
        modules[rel] = {
            "layer": layer_name(file.relative_to(std_root)),
            "status": "frozen",
            "lines": count_lines(file),
        }
    return modules


def render_registry(modules: Dict[str, Dict[str, object]]) -> str:
    """Deterministic one-entry-per-line JSON so registry diffs stay reviewable."""
    out = ["{", f'  "schema_version": {SCHEMA_VERSION},', '  "modules": {']
    keys = sorted(modules)
    for index, key in enumerate(keys):
        entry = modules[key]
        comma = "," if index < len(keys) - 1 else ""
        out.append(
            f'    "{key}": {{"layer": "{entry["layer"]}", '
            f'"status": "{entry["status"]}", "lines": {entry["lines"]}}}{comma}'
        )
    out += ["  }", "}"]
    return "\n".join(out) + "\n"


def load_registry(registry_path: Path) -> Tuple[Dict[str, Dict[str, object]], List[str]]:
    """Parse and schema-validate the registry file. Returns (modules, errors)."""
    if not registry_path.exists():
        return {}, [f"REGISTRY: {registry_path} does not exist; run "
                    f"`python scripts/std_layering.py --write-registry`"]
    try:
        data = json.loads(registry_path.read_text(encoding="utf-8"))
    except (json.JSONDecodeError, UnicodeDecodeError) as exc:
        return {}, [f"REGISTRY: {registry_path} is not valid JSON: {exc}"]
    errors: List[str] = []
    if not isinstance(data, dict) or data.get("schema_version") != SCHEMA_VERSION:
        errors.append(
            f"REGISTRY: {registry_path} needs top-level \"schema_version\": {SCHEMA_VERSION}"
        )
    modules_raw = data.get("modules") if isinstance(data, dict) else None
    if not isinstance(modules_raw, dict):
        errors.append(f"REGISTRY: {registry_path} needs a \"modules\" object")
        return {}, errors
    modules: Dict[str, Dict[str, object]] = {}
    for rel, entry in modules_raw.items():
        if not isinstance(entry, dict):
            errors.append(f"REGISTRY: {rel} entry is not an object")
            continue
        layer = entry.get("layer")
        status = entry.get("status")
        lines = entry.get("lines")
        if layer not in LAYERS:
            errors.append(f"REGISTRY: {rel} has unknown layer {layer!r}")
        if status not in VALID_STATUSES:
            errors.append(f"REGISTRY: {rel} has unknown status {status!r}")
        if not isinstance(lines, int) or isinstance(lines, bool) or lines < 0:
            errors.append(f"REGISTRY: {rel} needs a non-negative integer \"lines\"")
            continue
        modules[rel] = {"layer": layer, "status": status, "lines": lines}
    return modules, errors


def check_path_map(text: str, modules: Dict[str, Dict[str, object]]) -> List[str]:
    """Check the compiler's historical import table against the registry."""
    seen = set()
    errors = []
    for number, raw in enumerate(text.splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        prefix = f"std-path-map.txt:{number}"
        old, _, target = (part.strip() for part in line.partition("->"))
        if not re.fullmatch(r"std/(?:[A-Za-z0-9_-]+/)*[A-Za-z0-9_-]+[.]ae", old) or not target:
            errors.append(f"{prefix}: malformed redirect {line!r}")
            continue
        if old in seen:
            errors.append(f"{prefix}: duplicate historical import {old}")
        seen.add(old)
        if old[4:] in modules:
            errors.append(f"{prefix}: physical module shadows {old}")
        if target not in modules:
            errors.append(f"{prefix}: unregistered target {target} for {old}")
    return errors


def check_registry(
    std_root: Path = STD,
    registry_path: Path = ROOT / REGISTRY_RELPATH,
) -> Tuple[Dict[str, object], List[str]]:
    """Whitelist + freeze gate: every std module is registered, no entry is
    stale, and no `frozen` module grew past its baseline."""
    std_root = std_root.resolve()
    modules, errors = load_registry(registry_path)
    violations = list(errors)
    path_map = registry_path.with_name("std-path-map.txt")
    if not errors and path_map.is_file():
        violations.extend(check_path_map(path_map.read_text(encoding="utf-8"), modules))
    if errors:
        return {"modules": len(modules), "unregistered": [], "stale": [],
                "grew": [], "shrank": []}, violations

    disk = {
        file.relative_to(std_root).as_posix(): file
        for file in iter_std_files(std_root)
    }
    unregistered = sorted(set(disk) - set(modules))
    for rel in unregistered:
        violations.append(
            f"REGISTRY: {rel} is not registered in {registry_path.name} "
            f"(whitelist gate); register it with `--write-registry`"
        )
    stale = sorted(set(modules) - set(disk))
    for rel in stale:
        violations.append(f"REGISTRY: {rel} is registered but missing on disk")

    grew: List[str] = []
    shrank: List[str] = []
    for rel in sorted(set(modules) & set(disk)):
        entry = modules[rel]
        if entry["status"] != "frozen":
            continue
        current = count_lines(disk[rel])
        if current > entry["lines"]:
            grew.append(rel)
            violations.append(
                f"REGISTRY: {rel} grew from {entry['lines']} to {current} lines "
                f"(frozen ratchet); shrink it or re-baseline deliberately"
            )
        elif current < entry["lines"]:
            shrank.append(rel)

    by_status: Dict[str, int] = {status: 0 for status in VALID_STATUSES}
    for entry in modules.values():
        if entry["status"] in by_status:
            by_status[entry["status"]] += 1
    report = {
        "modules": len(modules),
        "by_status": by_status,
        "total_lines": sum(entry["lines"] for entry in modules.values()),
        "unregistered": unregistered,
        "stale": stale,
        "grew": grew,
        "shrank": shrank,
    }
    return report, violations


def write_registry(
    std_root: Path = STD,
    registry_path: Path = ROOT / REGISTRY_RELPATH,
    tighten: bool = False,
) -> Dict[str, object]:
    """Sync the registry file with the tree.

    Existing entries keep their status and line baseline (the freeze ratchet
    survives re-syncs); `--tighten` re-baselines every entry to the current
    line count after a deliberate shrink. Deleted files drop out, new files
    are added as `frozen` at their current size.
    """
    std_root = std_root.resolve()
    current = build_registry(std_root)
    existing, _ = load_registry(registry_path)
    modules: Dict[str, Dict[str, object]] = {}
    added = sorted(set(current) - set(existing))
    removed = sorted(set(existing) - set(current))
    for rel in sorted(current):
        if rel in existing and not tighten:
            modules[rel] = existing[rel]
        else:
            modules[rel] = current[rel]
    registry_path.parent.mkdir(parents=True, exist_ok=True)
    registry_path.write_text(render_registry(modules), encoding="utf-8", newline="\n")
    return {"added": added, "removed": removed, "kept": len(modules) - len(added),
            "tightened": tighten}


def print_human_report(layer_violations: List[str], registry_report: Dict[str, object],
                       registry_violations: List[str]) -> None:
    if not layer_violations and not registry_violations:
        print("std layering holds")
    else:
        print(f"{len(layer_violations)} std layering violations", file=sys.stderr)
        for violation in layer_violations:
            print(f"  {violation}", file=sys.stderr)
    if registry_report:
        by_status = registry_report.get("by_status", {})
        status_text = ", ".join(f"{status} {count}" for status, count in by_status.items())
        print(
            f"std registry: {registry_report.get('modules', 0)} modules "
            f"({status_text}), {registry_report.get('total_lines', 0)} lines"
        )
        if registry_report.get("shrank"):
            print(
                f"  {len(registry_report['shrank'])} module(s) shrank below baseline; "
                f"re-baseline with `--write-registry --tighten`"
            )
    if registry_violations:
        print(f"{len(registry_violations)} registry violations:", file=sys.stderr)
        for violation in registry_violations:
            print(f"  {violation}", file=sys.stderr)


def main(argv: List[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--write-registry", action="store_true",
                        help="sync spec/std-module-registry.json with the tree")
    parser.add_argument("--tighten", action="store_true",
                        help="with --write-registry: re-baseline frozen line counts")
    args = parser.parse_args(argv)

    if args.write_registry:
        summary = write_registry(tighten=args.tighten)
        print(
            f"registry written: {summary['kept']} kept, {len(summary['added'])} added, "
            f"{len(summary['removed'])} removed"
            + (" (baselines tightened)" if args.tighten else "")
        )
        for rel in summary["added"]:
            print(f"  + {rel}")
        for rel in summary["removed"]:
            print(f"  - {rel}")

    layer_violations = check()
    registry_report, registry_violations = check_registry()
    print_human_report(layer_violations, registry_report, registry_violations)
    return 1 if (layer_violations or registry_violations) else 0


if __name__ == "__main__":
    raise SystemExit(main())