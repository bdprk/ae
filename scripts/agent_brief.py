#!/usr/bin/env python3
"""One-command opening brief for a repository agent.

Replaces the prose checklist that used to live in AGENTS.md ("run git status,
read five documents, ..."). It prints the live state an agent needs instead of
asking the agent to reread documents that drift:

  - branch, HEAD, ahead/behind, dirty files
  - every worktree with its branch and dirty count
  - active area claims from <git-common-dir>/claims/*.json
  - open P0/P1 rows from docs/stabilization/known-issues.md
  - the last commits
  - the executable gates to run

Usage:
  python scripts/agent_brief.py
  python scripts/agent_brief.py --json
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path
from typing import Dict, List, Optional


def git(*args: str, cwd: Optional[Path] = None) -> str:
    result = subprocess.run(
        ["git", *args],
        cwd=str(cwd) if cwd else None,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if result.returncode != 0:
        raise SystemExit(f"git {' '.join(args)} failed: {result.stderr.strip()}")
    return result.stdout


def repo_state(cwd: Path) -> Dict[str, object]:
    status = git("status", "-sb", cwd=cwd).strip().splitlines()
    head = git("rev-parse", "--short", "HEAD", cwd=cwd).strip()
    branch = git("rev-parse", "--abbrev-ref", "HEAD", cwd=cwd).strip()
    dirty = [line for line in status[1:] if line.strip()]
    return {
        "head": head,
        "branch": branch,
        "status_line": status[0] if status else "",
        "dirty": dirty,
    }


def worktrees(cwd: Path) -> List[Dict[str, object]]:
    porcelain = git("worktree", "list", "--porcelain", cwd=cwd)
    entries: List[Dict[str, object]] = []
    current: Dict[str, object] = {}
    for line in porcelain.splitlines():
        if line.startswith("worktree "):
            if current:
                entries.append(current)
            current = {"path": line[len("worktree ") :]}
        elif line.startswith("branch "):
            current["branch"] = line[len("branch ") :].replace("refs/heads/", "")
        elif line.startswith("HEAD "):
            current["head"] = line[len("HEAD ") :]
    if current:
        entries.append(current)
    for entry in entries:
        path = Path(str(entry["path"]))
        try:
            count = git("-C", str(path), "status", "--porcelain").strip().splitlines()
            entry["dirty"] = len([line for line in count if line.strip()])
        except SystemExit:
            entry["dirty"] = -1
    return entries


def claims(cwd: Path) -> List[Dict[str, object]]:
    common = Path(git("rev-parse", "--git-common-dir", cwd=cwd).strip())
    if not common.is_absolute():
        common = (cwd / common).resolve()
    directory = common / "claims"
    if not directory.is_dir():
        return []
    result: List[Dict[str, object]] = []
    for path in sorted(directory.glob("*.json")):
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        result.append(
            {
                "area": payload.get("area", "?"),
                "agent": payload.get("agent", "?"),
                "branch": payload.get("branch", "?"),
                "since": payload.get("since", "?"),
            }
        )
    return result


def open_issues(root: Path) -> List[Dict[str, str]]:
    path = root / "docs" / "stabilization" / "known-issues.md"
    if not path.is_file():
        return []
    rows: List[Dict[str, str]] = []
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        stripped = line.strip()
        if not stripped.startswith("| F"):
            continue
        cells = [cell.strip() for cell in stripped.strip("|").split("|")]
        if len(cells) < 4:
            continue
        issue, priority, finding, status = cells[0], cells[1], cells[2], cells[3]
        if priority not in ("P0", "P1"):
            continue
        lowered = status.lower().lstrip("*")
        fixed = lowered.startswith("fixed") or lowered.startswith("resolved")
        if fixed:
            continue
        rows.append(
            {
                "id": issue,
                "priority": priority,
                "finding": finding,
                "status": status,
            }
        )
    return rows


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Print the live agent brief.")
    parser.add_argument("--root", default=None, help="repository root (default: script parent)")
    parser.add_argument("--json", action="store_true", help="emit JSON")
    args = parser.parse_args(argv)

    root = Path(args.root).resolve() if args.root else Path(__file__).resolve().parent.parent
    state = repo_state(root)
    trees = worktrees(root)
    active_claims = claims(root)
    issues = open_issues(root)
    log = git("log", "--oneline", "-6", cwd=root).strip().splitlines()

    if args.json:
        print(
            json.dumps(
                {
                    "state": state,
                    "worktrees": trees,
                    "claims": active_claims,
                    "open_p0_p1": issues,
                    "recent_commits": log,
                },
                indent=2,
            )
        )
        return 0

    print(f"HEAD {state['head']} ({state['branch']})")
    print(f"status: {state['status_line'] or 'clean'}")
    for line in state["dirty"][:15]:
        print(f"  {line}")
    if len(state["dirty"]) > 15:
        print(f"  ... {len(state['dirty']) - 15} more")

    print("worktrees:")
    for entry in trees:
        print(
            f"  {entry.get('branch', 'detached'):<34} dirty={entry.get('dirty')} "
            f"{entry.get('path')}"
        )

    print("claims:", "none" if not active_claims else "")
    for claim in active_claims:
        print(f"  {claim['area']:<12} {claim['agent']:<18} {claim['branch']} since {claim['since']}")

    print("open P0/P1:")
    if not issues:
        print("  none")
    for issue in issues:
        status = issue["status"]
        if len(status) > 110:
            status = status[:107] + "..."
        print(f"  {issue['id']} {issue['priority']} {issue['finding'][:90]}")
        print(f"      {status}")

    print("recent commits:")
    for line in log:
        print(f"  {line}")

    print("gates:")
    print("  python scripts/agent_brief.py")
    print("  python scripts/arch_lint.py --check")
    print("  python scripts/docs_lint.py --check")
    print("  python scripts/check_commits.py --range origin/main..HEAD")
    print("  python scripts/verify_cli_features.py --ae target/release/ae")
    return 0


if __name__ == "__main__":
    sys.exit(main())