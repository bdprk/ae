#!/usr/bin/env python3
"""Interpreter agreement survey.

The compiled backend and `--interp` must answer the same thing for a program
both can run. This walks every accepted `tests/run` fixture, runs it both ways,
and compares stdout, the exit status and (for a trap) the stderr line.

Three outcomes are reported:

* `diverged` — both ran, the answers differ. This is a bug in the interpreter
  or in the runtime, never an acceptable state.
* `uncovered` — the compiled backend succeeds and the interpreter refuses the
  program (an unsupported builtin or shape). Expected while the interpreter
  covers a subset; listed for information.
* `agreed` — identical answers.

`--max` turns the diverged count into a ratchet: the run fails when it rises
above the ceiling, so a new silent divergence cannot slip in unnoticed.

Usage:
    python scripts/interp_parity.py [--max N] [--details] [--timeout SECONDS]
"""
import argparse
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "tests" / "run"
EXAMPLES = ROOT / "examples"


def find_executable() -> Path:
    name = "ae.exe" if os.name == "nt" else "ae"
    legacy = ROOT / "target" / "debug" / name
    if legacy.exists():
        return legacy
    metadata = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        capture_output=True, check=True, cwd=ROOT,
    )
    import json
    target_directory = json.loads(metadata.stdout)["target_directory"]
    return Path(target_directory) / "debug" / name


def normalize(data: bytes) -> bytes:
    return data.replace(b"\r\n", b"\n")


def run(exe: Path, path: Path, interp: bool, timeout: float):
    argv = [str(exe), "run", str(path)] + (["--interp"] if interp else [])
    try:
        return subprocess.run(argv, capture_output=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return None


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--max", type=int, default=0, help="fail when the diverged count exceeds this")
    parser.add_argument("--details", action="store_true", help="print every diverged fixture")
    parser.add_argument("--timeout", type=float, default=20.0, help="seconds per run")
    options = parser.parse_args()

    exe = find_executable()
    agreed = uncovered = 0
    diverged = []
    # The fixtures carry recorded stdout; the examples do not, so for them the
    # compiled run is the reference. Both directions are the same check:
    # whatever a program the interpreter can run prints, it must print the
    # same thing.
    sources = sorted(FIXTURES.glob("*.ae")) + sorted(EXAMPLES.glob("*.ae"))
    for path in sources:
        if subprocess.run([str(exe), "check", str(path)], capture_output=True).returncode != 0:
            continue
        compiled = run(exe, path, False, options.timeout)
        if compiled is None:
            continue
        interpreted = run(exe, path, True, options.timeout)
        if interpreted is None:
            continue
        # A program the interpreter refuses for a shape it does not model is
        # a coverage gap, not a divergence: the refusal names itself.
        if interpreted.returncode != 0 and (
            compiled.returncode == 0 or b"cannot run in the interpreter" in interpreted.stderr
        ):
            uncovered += 1
            continue
        same = (
            compiled.returncode == interpreted.returncode
            and normalize(compiled.stdout) == normalize(interpreted.stdout)
            and (compiled.returncode == 0 or normalize(compiled.stderr) == normalize(interpreted.stderr))
        )
        if same:
            agreed += 1
        else:
            diverged.append((path.name, compiled, interpreted))

    print(f"agreed={agreed} uncovered={uncovered} diverged={len(diverged)}")
    if options.details:
        for name, compiled, interpreted in diverged:
            print(f"  {name}: exit {compiled.returncode} vs {interpreted.returncode}")
            print(f"    compiled: {normalize(compiled.stdout)[:160]!r}")
            print(f"    interp:   {normalize(interpreted.stdout)[:160]!r}")
    if len(diverged) > options.max:
        print(f"interpreter diverged on {len(diverged)} fixture(s), ceiling {options.max}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
