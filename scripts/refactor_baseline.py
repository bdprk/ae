#!/usr/bin/env python3
"""Record the Phase 0 compile, run, and binary-size baseline.

The script builds nothing by itself. Pass a built `ae` binary. It times
`examples/hello.ae`, the agent_cli dry run, and reports the binary size
plus the current tests/run fixture count.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def run_timed(command: list[str], cwd: Path, env: dict[str, str]) -> dict:
    started = time.perf_counter()
    completed = subprocess.run(
        command,
        cwd=cwd,
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    elapsed_ms = (time.perf_counter() - started) * 1000
    return {
        "command": command,
        "cwd": str(cwd),
        "exit_code": completed.returncode,
        "elapsed_ms": round(elapsed_ms, 1),
        "stdout": completed.stdout,
        "stderr": completed.stderr,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ae", required=True, help="Path to a built ae binary")
    parser.add_argument("--json", action="store_true", help="Print JSON only")
    args = parser.parse_args(argv)

    ae = Path(args.ae).resolve()
    if not ae.is_file():
        print(f"missing ae binary: {ae}", file=sys.stderr)
        return 2

    env = os.environ.copy()
    env["AE_STD"] = str(ROOT / "std")
    hello = run_timed([str(ae), "run", str(ROOT / "examples" / "hello.ae")], ROOT, env)

    dry_env = env.copy()
    dry_env["AE_DRY_RUN"] = "1"
    dry_env["AE_WORKSPACE"] = "."
    agent = run_timed([str(ae), "run"], ROOT / "examples" / "agent_cli", dry_env)

    report = {
        "ae": str(ae),
        "binary_bytes": ae.stat().st_size,
        "tests_run_fixtures": len(list((ROOT / "tests" / "run").glob("*.ae"))),
        "hello": {
            "exit_code": hello["exit_code"],
            "elapsed_ms": hello["elapsed_ms"],
            "stdout": hello["stdout"].strip(),
        },
        "agent_cli_dry_run": {
            "exit_code": agent["exit_code"],
            "elapsed_ms": agent["elapsed_ms"],
            "dry_run_ok": "DRY_RUN_OK" in agent["stdout"],
        },
    }
    ok = (
        hello["exit_code"] == 0
        and hello["stdout"].strip() == "42"
        and agent["exit_code"] == 0
        and report["agent_cli_dry_run"]["dry_run_ok"]
    )
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print("refactor_baseline:", "PASS" if ok else "FAIL")
        print(f"  binary_bytes: {report['binary_bytes']}")
        print(f"  tests_run_fixtures: {report['tests_run_fixtures']}")
        print(
            f"  hello: exit {hello['exit_code']} "
            f"{hello['elapsed_ms']} ms stdout={hello['stdout'].strip()!r}"
        )
        print(
            f"  agent_cli dry run: exit {agent['exit_code']} "
            f"{agent['elapsed_ms']} ms DRY_RUN_OK="
            f"{report['agent_cli_dry_run']['dry_run_ok']}"
        )
        if not ok:
            if hello["stderr"].strip():
                print(hello["stderr"])
            if agent["stderr"].strip():
                print(agent["stderr"])
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
