#!/usr/bin/env python3
"""Mechanical architecture linter for the `ae` compiler workspace.

Enforces the standing laws in `docs/architecture/constitution.md`:
1. Layer DAG Law: verifies `Cargo.toml` crate dependencies stay within the
   allowed acyclic layer graph.
2. Structural Budgets: enforces the 600-line ceiling on hand-written `.rs`
   files and a zero-growth ratchet on existing monoliths.
3. Explicit State Law: forbids `thread_local!` and `static mut` outside an
   explicit zero-growth allowlist, and ratchets thread-stack allocations so
   deep-recursion fallbacks can never grow further.
4. Compiler Purity & Edition Isolation: caps `IntrinsicId`/`OrthoTyKind`/
   `ThirExprKind` variant counts and forbids `Edition` references outside
   the syntax/hir boundary (`#[cfg(test)]` fixtures excepted).

Uses Python 3 standard library only (compatible with Python 3.8+).
"""

from __future__ import annotations

import argparse
import ast
import json
import pathlib
import re
import sys
from typing import Dict, List, Set, Tuple

MAX_FILE_LINES = 600
MAX_MOD_RS_LINES = 150
MAX_MAIN_RS_LINES = 100

# Exact allowed internal `ae-*` dependencies per workspace crate, matching
# `docs/architecture/constitution.md` §1.
ALLOWED_CRATE_DEPS: Dict[str, Set[str]] = {
    "ae-span": set(),
    "ae-syntax": {"ae-span"},
    "ae-ty": {"ae-span", "ae-syntax"},
    "ae-query": {"ae-span", "ae-syntax"},
    "ae-resolve": {"ae-span", "ae-syntax", "ae-ty"},
    "ae-layout": {"ae-span", "ae-ty"},
    "ae-mir": {"ae-span", "ae-ty"},
    "ae-hir": {"ae-span", "ae-syntax", "ae-resolve"},
    "ae-typeck": {"ae-span", "ae-ty", "ae-hir"},
    "ae-codegen-c": {"ae-span", "ae-ty", "ae-layout", "ae-mir"},
    "ae-codegen-wasm": {"ae-span", "ae-ty", "ae-layout", "ae-mir"},
    "ae-lsp": {"ae-span", "ae-syntax", "ae-query"},
    "ae-compiler": {
        "ae-span",
        "ae-syntax",
        "ae-ty",
        "ae-query",
        "ae-resolve",
        "ae-layout",
        "ae-mir",
        "ae-codegen-c",
        "ae-hir",
    },
    "ae": {
        "ae-span",
        "ae-syntax",
        "ae-ty",
        "ae-query",
        "ae-resolve",
        "ae-hir",
        "ae-lsp",
        "ae-compiler",
        "ae-codegen-wasm",
    },
}

# Zero-monolith ratchet: all 16/16 legacy >1,000-line files have been split.
# No hand-written `.rs` file may exceed `MAX_FILE_LINES`.
LINE_BUDGET_RATCHET: Dict[str, int] = {}

# Zero-ratchet `mod.rs` thinness (`MAX_MOD_RS_LINES = 150`): all `mod.rs` files
# are at or below 150 lines.
MOD_RS_RATCHET: Dict[str, int] = {}

# Edition isolation (constitution §1/§6.1): crates whose non-test code may
# not reference the `Edition` enum at all. Edition handling is closed inside
# `ae-syntax`/`ae-hir`; `#[cfg(test)]` fixtures may construct one.
EDITION_ISOLATION_PREFIXES = (
    "crates/ae-mir/",
    "crates/ae-codegen-c/",
    "crates/ae-codegen-wasm/",
    "crates/ae-typeck/",
)

# Thread-stack zero-growth ratchet (constitution §3): any `stack_size(...)`
# above `MAX_THREAD_STACK_BYTES` must be ratcheted at its current size. The
# two entries are the known deep-recursion fallbacks slated for removal in
# Phase 3, when an explicit HIR depth limit replaces the enlarged worker
# stack; no new or grown stack allocation may slip in meanwhile.
MAX_THREAD_STACK_BYTES = 1 * 1024 * 1024
STACK_BUDGET_RATCHET: Dict[str, int] = {
    "src/main.rs": 256 * 1024 * 1024,
    "crates/ae-compiler/src/frontend/driver.rs": 16 * 1024 * 1024,
}

# Explicit zero-growth allowlist for forbidden global-state patterns.
# Maps (posix_rel_path, pattern_name) -> max_occurrences.
FORBIDDEN_PATTERN_ALLOWLIST: Dict[Tuple[str, str], int] = {}

FORBIDDEN_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("thread_local!", re.compile(r"\bthread_local\s*!")),
    ("static mut", re.compile(r"\bstatic\s+mut\b")),
)


def parse_cargo_toml(path: pathlib.Path) -> Tuple[str, List[str]]:
    """Extract package name and internal `ae-*` dependencies from a Cargo.toml."""
    pkg_name = ""
    internal_deps: Set[str] = set()
    section = ""

    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        header = re.match(r"^\[([^\]]+)\]$", line)
        if header:
            section = header.group(1).strip()
            # Handle `[dependencies.ae-foo]` / `[dev-dependencies.ae-foo]` tables.
            for prefix in ("dependencies.", "dev-dependencies.", "build-dependencies."):
                if section.startswith(prefix):
                    dep = section[len(prefix) :].strip().strip('"')
                    if dep.startswith("ae-"):
                        internal_deps.add(dep)
            continue

        if section == "package":
            m = re.match(r'^name\s*=\s*"([^"]+)"', line)
            if m:
                pkg_name = m.group(1)
        elif section in ("dependencies", "dev-dependencies", "build-dependencies"):
            m = re.match(r"^([A-Za-z0-9_-]+)\s*=", line)
            if m and m.group(1).startswith("ae-"):
                internal_deps.add(m.group(1))

    return pkg_name, sorted(internal_deps)


def find_cycles(graph: Dict[str, List[str]]) -> List[List[str]]:
    """Return any cycles found in the directed crate dependency graph."""
    state: Dict[str, int] = {}  # 0=unvisited, 1=visiting, 2=done
    stack: List[str] = []
    cycles: List[List[str]] = []

    def dfs(node: str) -> None:
        state[node] = 1
        stack.append(node)
        for nxt in graph.get(node, []):
            nxt_state = state.get(nxt, 0)
            if nxt_state == 1:
                idx = stack.index(nxt)
                cycles.append(stack[idx:] + [nxt])
            elif nxt_state == 0 and nxt in graph:
                dfs(nxt)
        stack.pop()
        state[node] = 2

    for node in sorted(graph):
        if state.get(node, 0) == 0:
            dfs(node)
    return cycles


def check_crate_dag(root: pathlib.Path) -> Tuple[Dict[str, object], List[str]]:
    """Verify Cargo.toml dependencies against ALLOWED_CRATE_DEPS and acyclicity."""
    manifests = [root / "Cargo.toml"] + sorted((root / "crates").glob("*/Cargo.toml"))
    graph: Dict[str, List[str]] = {}
    violations: List[str] = []

    for manifest in manifests:
        pkg, deps = parse_cargo_toml(manifest)
        rel = manifest.relative_to(root).as_posix()
        if not pkg:
            violations.append(f"DAG: {rel} is missing [package].name")
            continue
        graph[pkg] = deps
        if pkg not in ALLOWED_CRATE_DEPS:
            violations.append(
                f"DAG: unregistered crate '{pkg}' ({rel}); add it to ALLOWED_CRATE_DEPS"
            )
            continue
        allowed = ALLOWED_CRATE_DEPS[pkg]
        for dep in deps:
            if dep not in allowed:
                violations.append(
                    f"DAG: forbidden dependency {pkg} -> {dep} in {rel}"
                )

    for cycle in find_cycles(graph):
        violations.append(f"DAG: dependency cycle detected: {' -> '.join(cycle)}")

    report = {
        "crates_checked": len(graph),
        "edges_checked": sum(len(v) for v in graph.values()),
        "graph": graph,
    }
    return report, violations


def iter_rust_files(root: pathlib.Path) -> List[pathlib.Path]:
    """Return all hand-written `.rs` files under `crates/` and `src/`."""
    files: List[pathlib.Path] = []
    for base in (root / "crates", root / "src"):
        if not base.exists():
            continue
        for p in base.rglob("*.rs"):
            if "target" in p.parts:
                continue
            files.append(p)
    return sorted(files)


def strip_rust_comments(text: str) -> str:
    """Remove `//` and `/* ... */` comments so prose/doc comments do not false-positive."""
    out: List[str] = []
    i = 0
    n = len(text)
    block_depth = 0
    in_line_comment = False
    in_string = False

    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""

        if in_line_comment:
            if ch == "\n":
                in_line_comment = False
                out.append(ch)
            i += 1
            continue

        if block_depth > 0:
            if ch == "/" and nxt == "*":
                block_depth += 1
                i += 2
            elif ch == "*" and nxt == "/":
                block_depth -= 1
                i += 2
            else:
                if ch == "\n":
                    out.append(ch)
                i += 1
            continue

        if in_string:
            out.append(ch)
            if ch == "\\" and i + 1 < n:
                out.append(text[i + 1])
                i += 2
                continue
            if ch == '"':
                in_string = False
            i += 1
            continue

        if ch == "/" and nxt == "/":
            in_line_comment = True
            i += 2
            continue
        if ch == "/" and nxt == "*":
            block_depth = 1
            i += 2
            continue
        if ch == '"':
            in_string = True
        out.append(ch)
        i += 1

    return "".join(out)


_CFG_TEST_ATTR = re.compile(r"#\[cfg\(\s*test\s*\)\]")
_STR_OR_CHAR = re.compile(r"\"(?:\\.|[^\"\\\n])*\"|'(?:\\.|[^'\\\n])'")
_CONST_SIZE_DEF = re.compile(
    r"\bconst\s+([A-Za-z_][A-Za-z0-9_]*)\s*:\s*(?:usize|u64|u32)\s*=\s*([^;]+);"
)


def strip_cfg_test_modules(text: str) -> str:
    """Blank out `#[cfg(test)]`-gated items (test fixtures) in place.

    Test-only code may construct `Edition` values without tripping the
    production Edition-isolation gate; anything outside a `#[cfg(test)]`
    item is preserved verbatim (newlines kept so line numbers survive).
    """
    out: List[str] = []
    i = 0
    n = len(text)
    while i < n:
        m = _CFG_TEST_ATTR.match(text, i)
        if m is None:
            out.append(text[i])
            i += 1
            continue
        j = m.end()
        while j < n and text[j] in " \t\r\n":
            j += 1
        brace = text.find("{", j)
        if brace == -1:
            out.append(text[i])
            i += 1
            continue
        end = _match_brace(text, brace)
        for k in range(i, end):
            out.append("\n" if text[k] == "\n" else " ")
        i = end
    return "".join(out)


def _match_brace(text: str, start: int) -> int:
    """Return the index just past the `{...}` block whose `{` is at `start`."""
    depth = 0
    i = start
    n = len(text)
    while i < n:
        m = _STR_OR_CHAR.match(text, i)
        if m is not None:
            i = m.end()
            continue
        ch = text[i]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    return n


def _balanced_paren_arg(text: str, open_idx: int) -> str:
    """Return the argument text of the call whose `(` is at `open_idx`."""
    depth = 0
    i = open_idx
    n = len(text)
    while i < n:
        m = _STR_OR_CHAR.match(text, i)
        if m is not None:
            i = m.end()
            continue
        ch = text[i]
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                return text[open_idx + 1 : i]
        i += 1
    return ""


def _eval_size_expr(expr: str, consts: Dict[str, str], _depth: int = 0) -> int:
    """Evaluate a pure integer arithmetic expression (digits, + - * / parens).

    Names resolve to same-file `const NAME: usize = ...` definitions.
    Raises ValueError when the expression is not a closed integer formula.
    """
    if _depth > 8:
        raise ValueError("const reference cycle in stack size expression")
    tree = ast.parse(expr.strip(), mode="eval")

    def walk(node: ast.AST) -> int:
        if isinstance(node, ast.Expression):
            return walk(node.body)
        if isinstance(node, ast.Constant) and isinstance(node.value, int):
            return node.value
        if isinstance(node, ast.BinOp) and isinstance(
            node.op, (ast.Add, ast.Sub, ast.Mult, ast.Div)
        ):
            left = walk(node.left)
            right = walk(node.right)
            if isinstance(node.op, ast.Add):
                return left + right
            if isinstance(node.op, ast.Sub):
                return left - right
            if isinstance(node.op, ast.Mult):
                return left * right
            return left // right
        if isinstance(node, ast.UnaryOp) and isinstance(node.op, ast.USub):
            return -walk(node.operand)
        if isinstance(node, ast.Name) and node.id in consts:
            return _eval_size_expr(consts[node.id], consts, _depth + 1)
        raise ValueError(f"unsupported expression element: {ast.dump(node)}")

    return walk(tree)


def check_file_budgets(
    root: pathlib.Path, rs_files: List[pathlib.Path]
) -> Tuple[Dict[str, object], List[str]]:
    """Enforce the 600-line ceiling, monolith ratchet, and stale-ratchet hygiene."""
    violations: List[str] = []
    ratchet_hits: List[Dict[str, object]] = []
    seen_ratchets: Set[str] = set()
    max_observed = 0
    max_observed_file = ""

    for path in rs_files:
        rel = path.relative_to(root).as_posix()
        lines = len(path.read_text(encoding="utf-8", errors="replace").splitlines())
        if lines > max_observed:
            max_observed = lines
            max_observed_file = rel

        if rel in LINE_BUDGET_RATCHET:
            seen_ratchets.add(rel)
            ceiling = LINE_BUDGET_RATCHET[rel]
            ratchet_hits.append({"file": rel, "lines": lines, "ratchet": ceiling})
            if lines > ceiling:
                violations.append(
                    f"BUDGET: {rel} has {lines} lines, exceeding ratchet ceiling {ceiling}"
                )
            elif lines <= MAX_FILE_LINES:
                violations.append(
                    f"RATCHET: {rel} is now {lines} lines (<= {MAX_FILE_LINES}); "
                    f"remove it from LINE_BUDGET_RATCHET in scripts/arch_lint.py"
                )
        elif lines > MAX_FILE_LINES:
            violations.append(
                f"BUDGET: {rel} has {lines} lines, exceeding {MAX_FILE_LINES}-line ceiling"
            )

    for rel in sorted(LINE_BUDGET_RATCHET):
        if rel not in seen_ratchets:
            violations.append(
                f"RATCHET: {rel} no longer exists; "
                f"remove it from LINE_BUDGET_RATCHET in scripts/arch_lint.py"
            )

    report = {
        "files_scanned": len(rs_files),
        "max_file_lines_ceiling": MAX_FILE_LINES,
        "ratcheted_monoliths": len(LINE_BUDGET_RATCHET),
        "largest_file": {"file": max_observed_file, "lines": max_observed},
    }
    return report, violations


def check_mod_rs_thinness(
    root: pathlib.Path, rs_files: List[pathlib.Path]
) -> Tuple[Dict[str, object], List[str]]:
    """Enforce the 150-line thinness gate on `mod.rs` files."""
    violations: List[str] = []
    mod_files = [p for p in rs_files if p.name == "mod.rs"]
    seen_ratchets: Set[str] = set()
    max_observed = 0
    max_observed_file = ""

    for path in mod_files:
        rel = path.relative_to(root).as_posix()
        lines = len(path.read_text(encoding="utf-8", errors="replace").splitlines())
        if lines > max_observed:
            max_observed = lines
            max_observed_file = rel

        if rel in MOD_RS_RATCHET:
            seen_ratchets.add(rel)
            ceiling = MOD_RS_RATCHET[rel]
            if lines > ceiling:
                violations.append(
                    f"MOD_RS: {rel} has {lines} lines, exceeding ratchet ceiling {ceiling}"
                )
            elif lines <= MAX_MOD_RS_LINES:
                violations.append(
                    f"RATCHET: {rel} is now {lines} lines (<= {MAX_MOD_RS_LINES}); "
                    f"remove it from MOD_RS_RATCHET in scripts/arch_lint.py"
                )
        elif lines > MAX_MOD_RS_LINES:
            violations.append(
                f"MOD_RS: {rel} has {lines} lines, exceeding {MAX_MOD_RS_LINES}-line mod.rs ceiling"
            )

    for rel in sorted(MOD_RS_RATCHET):
        if rel not in seen_ratchets:
            violations.append(
                f"RATCHET: {rel} no longer exists; "
                f"remove it from MOD_RS_RATCHET in scripts/arch_lint.py"
            )

    report = {
        "mod_rs_scanned": len(mod_files),
        "max_mod_rs_lines": MAX_MOD_RS_LINES,
        "ratcheted_mod_rs": len(MOD_RS_RATCHET),
        "largest_mod_rs": {"file": max_observed_file, "lines": max_observed},
    }
    return report, violations


def check_forbidden_patterns(
    root: pathlib.Path, rs_files: List[pathlib.Path]
) -> Tuple[Dict[str, object], List[str]]:
    """Scan `.rs` files for forbidden global-state constructs."""
    violations: List[str] = []
    counts: Dict[str, int] = {name: 0 for name, _ in FORBIDDEN_PATTERNS}

    for path in rs_files:
        rel = path.relative_to(root).as_posix()
        raw = path.read_text(encoding="utf-8", errors="replace")
        stripped = strip_rust_comments(raw)
        for name, pattern in FORBIDDEN_PATTERNS:
            matches = pattern.findall(stripped)
            if not matches:
                continue
            counts[name] += len(matches)
            allowed = FORBIDDEN_PATTERN_ALLOWLIST.get((rel, name), 0)
            if len(matches) > allowed:
                violations.append(
                    f"STATE: {rel} contains {len(matches)} occurrence(s) of '{name}' (allowed: {allowed})"
                )

    report = {
        "patterns_checked": [name for name, _ in FORBIDDEN_PATTERNS],
        "occurrences": counts,
        "allowlist_entries": len(FORBIDDEN_PATTERN_ALLOWLIST),
    }
    return report, violations


def check_main_rs_thinness(root: pathlib.Path) -> Tuple[Dict[str, object], List[str]]:
    """Enforce the 100-line thinness gate on `src/main.rs`."""
    main_path = root / "src" / "main.rs"
    violations: List[str] = []
    if not main_path.exists():
        violations.append("MAIN_RS: src/main.rs not found")
        return {"lines": 0, "max_main_rs_lines": MAX_MAIN_RS_LINES}, violations
    lines = len(main_path.read_text(encoding="utf-8", errors="replace").splitlines())
    if lines > MAX_MAIN_RS_LINES:
        violations.append(
            f"MAIN_RS: src/main.rs has {lines} lines, exceeding {MAX_MAIN_RS_LINES}-line ceiling"
        )
    return {"lines": lines, "max_main_rs_lines": MAX_MAIN_RS_LINES}, violations


# Anti-bloat ratchet (plan §6.3): the prelude RESERVED table may only shrink.
# §3.2 replaces the 179 builtin names with ~32 language keywords plus a minimal
# prelude whitelist; until that lands, the count is frozen so it can never grow.
RESERVED_CEILING = 179


def count_reserved_entries(path: pathlib.Path) -> int:
    """Count string entries in the prelude `RESERVED: &[&str]` table."""
    if not path.exists():
        return 0
    raw = strip_rust_comments(path.read_text(encoding="utf-8", errors="replace"))
    m = re.search(r"RESERVED:\s*&\[&str\]\s*=\s*&\[(.*?)\];", raw, re.DOTALL)
    if not m:
        return 0
    return len(re.findall(r'"[^"]+"', m.group(1)))


def check_compiler_purity(
    root: pathlib.Path, rs_files: List[pathlib.Path]
) -> Tuple[Dict[str, object], List[str]]:
    """Enforce anti-bloat (IntrinsicId <= 25, OrthoTyKind <= 18, RESERVED ratchet) and Edition isolation."""
    violations: List[str] = []

    def count_enum_variants(path: pathlib.Path, enum_name: str) -> int:
        if not path.exists():
            return 0
        raw = strip_rust_comments(path.read_text(encoding="utf-8", errors="replace"))
        m = re.search(rf"pub\s+enum\s+{enum_name}\s*\{{(.*?)\n\}}", raw, re.DOTALL)
        if not m:
            return 0
        body = m.group(1)
        return sum(1 for line in body.splitlines() if re.match(r"^\s*[A-Z][A-Za-z0-9_]*", line))

    intrinsics = count_enum_variants(root / "crates/ae-ty/src/intrinsic.rs", "IntrinsicId")
    if intrinsics > 25:
        violations.append(f"PURITY: IntrinsicId has {intrinsics} variants (ceiling 25)")

    ortho_tys = count_enum_variants(root / "crates/ae-ty/src/ctx.rs", "OrthoTyKind")
    if ortho_tys > 18:
        violations.append(f"PURITY: OrthoTyKind has {ortho_tys} variants (ceiling 18)")

    thir_exprs = count_enum_variants(root / "crates/ae-typeck/src/thir.rs", "ThirExprKind")
    if thir_exprs > 25:
        violations.append(f"PURITY: ThirExprKind has {thir_exprs} variants (ceiling 25)")

    reserved = count_reserved_entries(root / "crates/ae-compiler/src/frontend/prelude.rs")
    if reserved > RESERVED_CEILING:
        violations.append(
            f"PURITY: prelude RESERVED has {reserved} entries "
            f"(ratchet ceiling {RESERVED_CEILING}; plan §3.2 target: keywords + minimal whitelist)"
        )

    edition_leaks: List[str] = []
    for path in rs_files:
        rel = path.relative_to(root).as_posix()
        if not rel.startswith(EDITION_ISOLATION_PREFIXES):
            continue
        stripped = strip_rust_comments(path.read_text(encoding="utf-8", errors="replace"))
        stripped = strip_cfg_test_modules(stripped)
        if re.search(r"\bEdition\b", stripped):
            edition_leaks.append(rel)
            violations.append(
                f"EDITION: {rel} references Edition outside the syntax/hir boundary"
            )

    return {
        "intrinsic_variants": intrinsics,
        "ortho_ty_variants": ortho_tys,
        "thir_expr_variants": thir_exprs,
        "reserved_entries": reserved,
        "edition_leaks": len(edition_leaks),
    }, violations


def check_stack_sizes(
    root: pathlib.Path, rs_files: List[pathlib.Path]
) -> Tuple[Dict[str, object], List[str]]:
    """Enforce the thread-stack zero-growth ratchet (constitution §3)."""
    violations: List[str] = []
    seen: Set[str] = set()
    calls = 0

    for path in rs_files:
        rel = path.relative_to(root).as_posix()
        stripped = strip_rust_comments(path.read_text(encoding="utf-8", errors="replace"))
        consts = {m.group(1): m.group(2) for m in _CONST_SIZE_DEF.finditer(stripped)}
        for m in re.finditer(r"\bstack_size\s*\(", stripped):
            calls += 1
            arg = _balanced_paren_arg(stripped, m.end() - 1)
            try:
                value = _eval_size_expr(arg, consts)
            except (ValueError, SyntaxError, RecursionError):
                violations.append(
                    f"STACK: {rel} has an unresolvable stack_size argument; "
                    f"use a literal or a same-file const expression"
                )
                continue
            seen.add(rel)
            ceiling = STACK_BUDGET_RATCHET.get(rel)
            if value > MAX_THREAD_STACK_BYTES:
                if ceiling is None:
                    violations.append(
                        f"STACK: {rel} requests {value} bytes "
                        f"(> {MAX_THREAD_STACK_BYTES}); reduce it or add a "
                        f"STACK_BUDGET_RATCHET entry"
                    )
                elif value > ceiling:
                    violations.append(
                        f"STACK: {rel} grew stack_size to {value} bytes "
                        f"(ratchet ceiling {ceiling})"
                    )
            elif ceiling is not None:
                violations.append(
                    f"RATCHET: {rel} stack_size is now {value} bytes "
                    f"(<= {MAX_THREAD_STACK_BYTES}); "
                    f"remove it from STACK_BUDGET_RATCHET in scripts/arch_lint.py"
                )

    for rel in sorted(STACK_BUDGET_RATCHET):
        if rel not in seen:
            violations.append(
                f"RATCHET: {rel} no longer has a stack_size call; "
                f"remove it from STACK_BUDGET_RATCHET in scripts/arch_lint.py"
            )

    report = {
        "stack_calls": calls,
        "ratcheted": len(STACK_BUDGET_RATCHET),
        "max_unratcheted_bytes": MAX_THREAD_STACK_BYTES,
    }
    return report, violations


def run_lint(root: pathlib.Path) -> Dict[str, object]:
    """Run all architectural checks and return a structured report."""
    dag_report, dag_violations = check_crate_dag(root)
    rs_files = iter_rust_files(root)
    budget_report, budget_violations = check_file_budgets(root, rs_files)
    mod_rs_report, mod_rs_violations = check_mod_rs_thinness(root, rs_files)
    main_rs_report, main_rs_violations = check_main_rs_thinness(root)
    state_report, state_violations = check_forbidden_patterns(root, rs_files)
    purity_report, purity_violations = check_compiler_purity(root, rs_files)
    stack_report, stack_violations = check_stack_sizes(root, rs_files)

    violations = (
        dag_violations
        + budget_violations
        + mod_rs_violations
        + main_rs_violations
        + state_violations
        + purity_violations
        + stack_violations
    )
    return {
        "ok": len(violations) == 0,
        "summary": {
            "crates_checked": dag_report["crates_checked"],
            "crate_edges_checked": dag_report["edges_checked"],
            "rs_files_scanned": budget_report["files_scanned"],
            "ratcheted_monoliths": budget_report["ratcheted_monoliths"],
            "mod_rs_scanned": mod_rs_report["mod_rs_scanned"],
            "ratcheted_mod_rs": mod_rs_report["ratcheted_mod_rs"],
            "main_rs_lines": main_rs_report["lines"],
            "forbidden_pattern_hits": sum(state_report["occurrences"].values()),
            "thread_stack_calls": stack_report["stack_calls"],
            "violation_count": len(violations),
        },
        "dag": dag_report,
        "file_budgets": budget_report,
        "mod_rs_thinness": mod_rs_report,
        "main_rs_thinness": main_rs_report,
        "forbidden_patterns": state_report,
        "compiler_purity": purity_report,
        "thread_stacks": stack_report,
        "violations": violations,
    }


def print_human_report(report: Dict[str, object]) -> None:
    """Print a crisp architectural health summary."""
    s = report["summary"]
    largest = report["file_budgets"]["largest_file"]
    largest_mod = report["mod_rs_thinness"]["largest_mod_rs"]
    status = "PASS" if report["ok"] else "FAIL"
    print(f"arch_lint: {status}")
    print(
        f"  DAG:      {s['crates_checked']} crates, "
        f"{s['crate_edges_checked']} internal edges, 0 cycles/upward edges"
        if not any(v.startswith("DAG:") for v in report["violations"])
        else f"  DAG:      {s['crates_checked']} crates, "
        f"{s['crate_edges_checked']} internal edges (violations found)"
    )
    print(
        f"  Budgets:  {s['rs_files_scanned']} .rs files, "
        f"{s['ratcheted_monoliths']} ratcheted monoliths "
        f"(ceiling {MAX_FILE_LINES}; largest: {largest['file']} at {largest['lines']} lines)"
    )
    print(
        f"  mod.rs:   {s['mod_rs_scanned']} files, "
        f"{s['ratcheted_mod_rs']} ratcheted "
        f"(ceiling {MAX_MOD_RS_LINES}; largest: {largest_mod['file']} at {largest_mod['lines']} lines)"
    )
    print(
        f"  main.rs:  {s['main_rs_lines']} lines (ceiling {MAX_MAIN_RS_LINES})"
    )
    print(
        f"  State:    {s['forbidden_pattern_hits']} thread_local!/static mut hits "
        f"(allowlist: {report['forbidden_patterns']['allowlist_entries']})"
    )
    purity = report["compiler_purity"]
    stacks = report["thread_stacks"]
    print(
        f"  Purity:   IntrinsicId {purity['intrinsic_variants']}/25, "
        f"OrthoTyKind {purity['ortho_ty_variants']}/18, "
        f"ThirExprKind {purity['thir_expr_variants']}/25, "
        f"Edition leaks {purity['edition_leaks']}"
    )
    print(
        f"  Stacks:   {stacks['stack_calls']} stack_size call(s), "
        f"{stacks['ratcheted']} ratcheted "
        f"(ceiling {stacks['max_unratcheted_bytes']} bytes without ratchet)"
    )
    if report["violations"]:
        print("Violations:")
        for v in report["violations"]:
            print(f"  - {v}")


def main(argv: List[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=(
            "Enforce ae compiler architectural laws "
            "(DAG, budgets, state, purity, edition isolation, stack ratchet)."
        )
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Run all architectural checks and exit non-zero on violations (default).",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit full machine-readable JSON report to stdout.",
    )
    args = parser.parse_args(argv)

    root = pathlib.Path(__file__).resolve().parent.parent
    report = run_lint(root)

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print_human_report(report)

    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
