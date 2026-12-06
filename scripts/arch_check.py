#!/usr/bin/env python3
"""Architecture ratchet for the rules in docs/architecture/overview.md.

The check has three jobs, all of which fail closed:

1. A hand-written Rust file stays under 1,000 lines, and a `mod.rs` stays
   under 500. The files that were already over the limit at the 1.0.2
   baseline are listed in `BASELINE` with their current size. They may
   shrink, but they may never grow; once one reaches its limit the entry
   must be removed from `BASELINE`.
2. A crate may depend only on a lower-ranked crate. The rank table names
   the one direction the pipeline is allowed to point; an unknown crate or
   an upward edge is a failure.
3. Production code has no `thread_local!` registry. Compilation state lives
   in an explicit context (F2 in docs/stabilization/known-issues.md).

The script prints one violation per line and exits non-zero on any finding.
Run it from anywhere; paths resolve from this file.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUST_LIMIT = 1_000
MOD_LIMIT = 500

# Ceilings accepted at the 1.0.2 baseline. Shrink a file freely; do not raise
# a ceiling in the same change that grows the file. Delete an entry once the
# file is at or below its limit.
BASELINE = {
    "crates/ae-compiler/src/frontend/lower_expr.rs": 2974,
    "crates/ae-compiler/src/frontend/mir_pure.rs": 2726,
    "crates/ae-compiler/src/frontend/codegen.rs": 2701,
    "crates/ae-compiler/src/frontend/interp/eval_expr.rs": 2031,
    "crates/ae-resolve/src/resolve.rs": 1780,
    "crates/ae-compiler/src/frontend/declarations.rs": 1696,
    "crates/ae-compiler/src/frontend/mir.rs": 1513,
    "crates/ae-mir/src/borrowck.rs": 1388,
    "crates/ae-query/src/lib.rs": 1322,
    "crates/ae-compiler/src/frontend/lower_stmt.rs": 1317,
    "crates/ae-compiler/src/frontend/types.rs": 1208,
    "crates/ae-compiler/src/frontend/interp/eval_stmt.rs": 1154,
    "crates/ae-syntax/src/declaration.rs": 1105,
    "crates/ae-compiler/src/frontend/c_output.rs": 1077,
    "crates/ae-codegen-c/src/types.rs": 1044,
}

# Lower rank = lower layer. A dependency must point strictly down this table.
CRATE_RANK = {
    "ae-span": 0,
    "ae-syntax": 1,
    "ae-ty": 2,
    "ae-resolve": 3,
    "ae-hir": 4,
    "ae-mir": 3,
    "ae-query": 3,
    "ae-layout": 4,
    "ae-codegen-c": 5,
    "ae-compiler": 6,
    "ae-lsp": 6,
    "ae": 7,
}

PACKAGE_NAME = re.compile(r'^name\s*=\s*"([^"]+)"')
PATH_DEPENDENCY = re.compile(
    r'^([A-Za-z0-9_-]+)\s*=\s*\{[^}]*path\s*=\s*"([^"]+)"'
)
THREAD_LOCAL = re.compile(r"\bthread_local!\s*[\{\(\[]")


def read_text(path: Path) -> str:
    return path.read_text(encoding="utf-8", errors="replace")


def rust_files(root: Path):
    """Every hand-written Rust file under `crates/` and `src/`."""
    for base in (root / "crates", root / "src"):
        if not base.exists():
            continue
        for path in sorted(base.rglob("*.rs")):
            if "target" in path.parts:
                continue
            yield path


def relative(root: Path, path: Path) -> str:
    return path.relative_to(root).as_posix()


def is_test_file(relative_path: str) -> bool:
    name = Path(relative_path).name
    return (
        name == "tests.rs"
        or name.endswith("_tests.rs")
        or "/tests/" in f"/{relative_path}"
    )


def check_sizes(root: Path, baseline: dict[str, int] | None = None):
    """Return size-rule violations for the tree at `root`."""
    baseline = BASELINE if baseline is None else baseline
    violations = []
    for path in rust_files(root):
        name = relative(root, path)
        lines = len(read_text(path).splitlines())
        limit = MOD_LIMIT if path.name == "mod.rs" else RUST_LIMIT
        ceiling = baseline.get(name)
        if lines <= limit:
            if ceiling is not None:
                violations.append(
                    f"{name}: {lines} lines is within the {limit}-line limit; "
                    "remove it from BASELINE"
                )
            continue
        if ceiling is None:
            violations.append(
                f"{name}: {lines} lines exceeds the {limit}-line limit"
            )
        elif lines > ceiling:
            violations.append(
                f"{name}: grew from the accepted {ceiling} lines to {lines}"
            )
    return violations


def package_name(manifest: str) -> str | None:
    in_package = False
    for raw_line in manifest.splitlines():
        line = raw_line.strip()
        if line.startswith("[") and line.endswith("]"):
            in_package = line == "[package]"
            continue
        if in_package:
            match = PACKAGE_NAME.match(line)
            if match:
                return match.group(1)
    return None


def path_dependencies(manifest: str):
    """Yield `(dependency name, path value)` from the `[dependencies]` table."""
    in_dependencies = False
    for raw_line in manifest.splitlines():
        line = raw_line.strip()
        if line.startswith("[") and line.endswith("]"):
            in_dependencies = line == "[dependencies]"
            continue
        if in_dependencies:
            match = PATH_DEPENDENCY.match(line)
            if match:
                yield match.group(1), match.group(2)


def manifests(root: Path):
    root_manifest = root / "Cargo.toml"
    if root_manifest.exists():
        yield root_manifest
    crates = root / "crates"
    if crates.exists():
        for manifest in sorted(crates.glob("*/Cargo.toml")):
            yield manifest


def check_crate_ranks(root: Path, ranks: dict[str, int] | None = None):
    """Return dependency-direction violations for the workspace at `root`."""
    ranks = CRATE_RANK if ranks is None else ranks
    violations = []
    for manifest_path in manifests(root):
        manifest = read_text(manifest_path)
        name = package_name(manifest)
        if name is None:
            continue
        if name not in ranks:
            violations.append(
                f"{relative(root, manifest_path)}: package {name!r} has no "
                "rank in CRATE_RANK"
            )
            continue
        for dependency, dependency_path in path_dependencies(manifest):
            target = (manifest_path.parent / dependency_path).resolve()
            target_manifest = target / "Cargo.toml"
            if not target_manifest.exists():
                violations.append(
                    f"{relative(root, manifest_path)}: dependency {dependency!r} "
                    f"points at {dependency_path!r}, which has no Cargo.toml"
                )
                continue
            target_name = package_name(read_text(target_manifest))
            if target_name is None or target_name not in ranks:
                violations.append(
                    f"{relative(root, manifest_path)}: dependency {dependency!r} "
                    "is a package with no rank in CRATE_RANK"
                )
                continue
            if ranks[target_name] >= ranks[name]:
                violations.append(
                    f"{relative(root, manifest_path)}: {name} (rank "
                    f"{ranks[name]}) depends on {target_name} (rank "
                    f"{ranks[target_name]}); dependencies must point down"
                )
    return violations


def check_thread_local(root: Path):
    """Return production `thread_local!` registries; tests may use them."""
    violations = []
    for path in rust_files(root):
        name = relative(root, path)
        if is_test_file(name):
            continue
        for line_number, line in enumerate(read_text(path).splitlines(), 1):
            if line.lstrip().startswith("//"):
                continue
            if THREAD_LOCAL.search(line):
                violations.append(
                    f"{name}:{line_number}: thread_local! registry in "
                    "production code"
                )
    return violations


def check(root: Path = ROOT, baseline: dict[str, int] | None = None,
          ranks: dict[str, int] | None = None):
    """Return every architecture violation for the tree at `root`."""
    return (
        check_sizes(root, baseline)
        + check_crate_ranks(root, ranks)
        + check_thread_local(root)
    )


def main() -> int:
    violations = check(ROOT)
    if violations:
        print(f"{len(violations)} architecture violations:", file=sys.stderr)
        for violation in violations:
            print(f"  {violation}", file=sys.stderr)
        return 1
    crates = len(list((ROOT / "crates").glob("*/Cargo.toml"))) if (ROOT / "crates").exists() else 0
    print(
        f"architecture holds: {crates} crates, "
        f"{len(BASELINE)} accepted size ceilings, "
        "0 thread_local registries"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())