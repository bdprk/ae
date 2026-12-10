#!/usr/bin/env python3
"""Release-candidate gate for the 1.0 train.

Checks, in order:

1. the `[package]` version in Cargo.toml matches `ae version --json`;
2. CHANGELOG.md has a `## [<version>]` section;
3. `scripts/check_conformance.py` passes;
4. `scripts/spec_coverage.py` passes;
5. `scripts/api_diff.py --check` reports no removed or changed stable std items;
6. `scripts/std_doc_check.py` reports every public stable std item documented;
7. `scripts/downstream_corpus.py` runs the pinned legacy packages;
8. `cargo check --workspace --locked` passes.

Run it from the repository root (or any directory): paths resolve from this
file. Exit status is 0 only when every check passes, so CI and a release
manager can use it as a single gate.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


@dataclass
class CheckResult:
    name: str
    passed: bool
    detail: str


def workspace_version(cargo_toml_text: str) -> str:
    """Return `[package] version` without requiring a TOML parser."""
    in_package = False
    for raw_line in cargo_toml_text.splitlines():
        line = raw_line.strip()
        if line.startswith("[") and line.endswith("]"):
            in_package = line == "[package]"
            continue
        if in_package:
            match = re.fullmatch(r'version\s*=\s*"([^"]+)"', line)
            if match:
                return match.group(1)
    raise ValueError("Cargo.toml has no [package] version")


def changelog_has_version(changelog_text: str, version: str) -> bool:
    """Whether CHANGELOG.md contains a `## [<version>]` heading."""
    return re.search(
        rf"^##\s+\[{re.escape(version)}\]", changelog_text, re.MULTILINE
    ) is not None


def run_command(command: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        command,
        cwd=ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )


def tail(text: str, lines: int = 12) -> str:
    cleaned = [line.rstrip() for line in text.strip().splitlines()[-lines:]]
    return "\n".join(cleaned) if cleaned else "(no output)"


def ae_version_json() -> dict[str, str]:
    # The workspace also ships the ae-lsp binary, so pick the CLI explicitly
    # instead of letting cargo guess between `ae` and `ae-lsp`.
    result = run_command(
        ["cargo", "run", "--quiet", "--locked", "--bin", "ae", "--", "version", "--json"]
    )
    if result.returncode != 0:
        raise RuntimeError(
            f"`cargo run --bin ae -- version --json` failed:\n{tail(result.stderr)}"
        )
    try:
        payload = json.loads(result.stdout)
    except json.JSONDecodeError as error:
        raise RuntimeError(
            f"`ae version --json` did not print JSON ({error}):\n{tail(result.stdout)}"
        ) from error
    required = ("name", "version", "target_os", "target_arch")
    missing = [key for key in required if key not in payload]
    if missing:
        raise RuntimeError(
            "`ae version --json` is missing " + ", ".join(missing)
        )
    return payload


def run_python_script(script: str, *arguments: str) -> str:
    result = run_command([sys.executable, "-I", str(ROOT / "scripts" / script), *arguments])
    if result.returncode != 0:
        raise RuntimeError(
            f"{script} failed (exit {result.returncode}):\n"
            f"{tail(result.stderr or result.stdout)}"
        )
    output = (result.stdout or result.stderr).strip().splitlines()
    return output[-1] if output else "ok"


def main() -> int:
    try:
        cargo_text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
        version = workspace_version(cargo_text)
    except Exception as error:  # noqa: BLE001 - a broken tree must fail closed
        print(f"release-check: cannot read workspace version: {error}", file=sys.stderr)
        return 1

    results: list[CheckResult] = []

    def check(name: str, operation) -> None:
        try:
            results.append(CheckResult(name, True, operation()))
        except Exception as error:  # noqa: BLE001 - report every check's failure
            results.append(CheckResult(name, False, str(error)))

    def version_matches() -> str:
        payload = ae_version_json()
        if payload["name"] != "ae":
            raise RuntimeError(
                f"`ae version --json` reports name {payload['name']!r}, expected 'ae'"
            )
        if payload["version"] != version:
            raise RuntimeError(
                f"Cargo.toml says {version}, `ae version --json` says "
                f"{payload['version']}"
            )
        return f"{version} ({payload['target_os']}/{payload['target_arch']})"

    check("workspace version matches `ae version --json`", version_matches)

    def changelog_entry() -> str:
        text = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
        if not changelog_has_version(text, version):
            raise RuntimeError(f'CHANGELOG.md has no "## [{version}]" section')
        return f"[{version}]"

    check("CHANGELOG has an entry for the current version", changelog_entry)
    check(
        "check_conformance.py",
        lambda: run_python_script("check_conformance.py"),
    )
    check("spec_coverage.py", lambda: run_python_script("spec_coverage.py"))
    check("api_diff.py --check", lambda: run_python_script("api_diff.py", "--check"))
    check("std_doc_check.py", lambda: run_python_script("std_doc_check.py"))
    check("downstream_corpus.py", lambda: run_python_script("downstream_corpus.py"))

    def cargo_check() -> str:
        result = run_command(["cargo", "check", "--workspace", "--locked"])
        if result.returncode != 0:
            raise RuntimeError(
                f"cargo check failed (exit {result.returncode}):\n"
                f"{tail(result.stderr or result.stdout, lines=20)}"
            )
        return "ok"

    check("cargo check --workspace --locked", cargo_check)

    print(f"release-check: ae {version}")
    for result in results:
        status = "PASS" if result.passed else "FAIL"
        print(f"[{status}] {result.name}")
        for line in result.detail.splitlines():
            print(f"       {line}")
    failed = sum(1 for result in results if not result.passed)
    print()
    print(f"{len(results) - failed} passed, {failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
