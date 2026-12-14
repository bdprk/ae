#!/usr/bin/env python3
"""Check that relative links in tracked Markdown resolve to real files.

This replaces the prose rule "docs must reference live files": a broken
architecture link, a deleted ADR, or a renamed guide fails the build instead of
rotting in the repository.

Checks every tracked `*.md` file:
  - inline links:   [text](relative/path.md#anchor)
  - reference defs: [label]: relative/path.md
Skips external URLs, `mailto:`, site-root (`/...`) links, and pure anchors.
Fenced code blocks and inline code are ignored so examples do not false-positive.

Usage:
  python scripts/docs_lint.py --check
  python scripts/docs_lint.py --check --json
  python scripts/docs_lint.py --root path/to/repo --check

Exit codes: 0 clean, 1 broken links, 2 usage error.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import urllib.parse
from pathlib import Path
from typing import Iterable, List, NamedTuple, Optional

LINK_RE = re.compile(
    r"!?\[[^\]]*\]\(\s*(<[^>]*>|[^)\s]+)(?:\s+[\"'][^\"']*[\"'])?\s*\)"
)
REF_RE = re.compile(r"^\s{0,3}\[[^\]]+\]:\s*(<[^>]*>|\S+)")
SCHEME_RE = re.compile(r"^[A-Za-z][A-Za-z0-9+.-]*:")


class Issue(NamedTuple):
    file: str
    line: int
    target: str
    reason: str


def tracked_markdown(root: Path) -> List[Path]:
    """Return tracked Markdown files, falling back to a filesystem walk."""
    result = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z", "--", "*.md"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if result.returncode == 0:
        return [
            root / name
            for name in result.stdout.split("\0")
            if name.strip()
        ]
    return sorted(root.rglob("*.md"))


def visible_lines(text: str) -> List[str]:
    """Blank fenced-code content while preserving line numbers; strip inline code."""
    lines = text.splitlines()
    visible: List[str] = []
    fence: Optional[str] = None
    for line in lines:
        stripped = line.lstrip()
        if stripped.startswith("```") or stripped.startswith("~~~"):
            marker = stripped[:3]
            if fence is None:
                fence = marker
            elif stripped.startswith(fence):
                fence = None
            visible.append("")
            continue
        if fence is not None:
            visible.append("")
            continue
        visible.append(re.sub(r"`[^`]*`", "", line))
    return visible


def clean_target(raw: str) -> str:
    raw = raw.strip()
    if raw.startswith("<") and raw.endswith(">"):
        raw = raw[1:-1]
    return raw


def skipped(target: str) -> bool:
    return (
        not target
        or target.startswith("#")
        or target.startswith("/")
        or target.startswith("//")
        or SCHEME_RE.match(target) is not None
        or "{" in target
        or "}" in target
    )


def check_target(source: Path, line: int, raw: str) -> Optional[Issue]:
    target = clean_target(raw)
    if skipped(target):
        return None
    target = target.split("#", 1)[0]
    target = urllib.parse.unquote(target)
    if not target:
        return None
    candidate = (source.parent / target).resolve()
    if not candidate.exists():
        return Issue(
            file=str(source),
            line=line,
            target=target,
            reason="target does not exist",
        )
    return None


def lint_files(root: Path, files: Iterable[Path]) -> List[Issue]:
    issues: List[Issue] = []
    for path in files:
        try:
            text = path.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        for number, line in enumerate(visible_lines(text), start=1):
            for match in LINK_RE.finditer(line):
                issue = check_target(path, number, match.group(1))
                if issue:
                    issues.append(issue)
            ref = REF_RE.match(line)
            if ref:
                issue = check_target(path, number, ref.group(1))
                if issue:
                    issues.append(issue)
    return issues


def display_path(root: Path, issue: Issue) -> str:
    path = Path(issue.file)
    try:
        return path.resolve().relative_to(root.resolve()).as_posix()
    except ValueError:
        return path.as_posix()


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Check relative Markdown links.")
    parser.add_argument("--root", default=None, help="repository root (default: script parent)")
    parser.add_argument("--check", action="store_true", help="exit non-zero on broken links (default)")
    parser.add_argument("--json", action="store_true", help="emit a machine-readable report")
    args = parser.parse_args(argv)

    root = Path(args.root).resolve() if args.root else Path(__file__).resolve().parent.parent
    files = tracked_markdown(root)
    issues = lint_files(root, files)

    if args.json:
        print(
            json.dumps(
                {
                    "ok": not issues,
                    "files_scanned": len(files),
                    "issues": [
                        {
                            "file": display_path(root, issue),
                            "line": issue.line,
                            "target": issue.target,
                            "reason": issue.reason,
                        }
                        for issue in issues
                    ],
                },
                indent=2,
            )
        )
    else:
        for issue in issues:
            print(
                f"{display_path(root, issue)}:{issue.line}: {issue.target} ({issue.reason})",
                file=sys.stderr,
            )
        status = "PASS" if not issues else "FAIL"
        print(
            f"docs-lint: {status} ({len(files)} files checked, "
            f"{len(issues)} broken link(s))"
        )

    return 0 if not issues else 1


if __name__ == "__main__":
    sys.exit(main())