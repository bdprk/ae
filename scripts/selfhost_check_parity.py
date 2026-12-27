#!/usr/bin/env python3
"""Parity gate for the combined AE-written checker pipeline.

Builds `selfhost/parser.ae`, `selfhost/resolver.ae`, `selfhost/typechecker.ae`
and `selfhost/mir.ae` once, then checks the three corpora end to end:

* every `tests/run` and `examples` program the Rust checker accepts must pass
  all four stages (99.5% floor);
* every `tests/ui` program the Rust checker rejects must be rejected by at
  least one stage (30% floor; the ratchet records the current negative surface).
"""
from __future__ import annotations

import argparse
import subprocess
import sys
import tempfile
from pathlib import Path

# Isolated/embedded CPython installs (sys.flags.isolated) do not put the
# script directory on sys.path, so add it explicitly before the sibling import.
ROOT = Path(__file__).resolve().parent.parent
if str(ROOT / "scripts") not in sys.path:
    sys.path.insert(0, str(ROOT / "scripts"))

import selfhost_check  # noqa: E402  (path set up above)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ae", help="Rust seed compiler binary")
    parser.add_argument("--backend", choices=["legacy", "pure"], default="pure")
    args = parser.parse_args()

    ae = selfhost_check.find_ae(args.ae)
    accepted_failures: list[str] = []
    rejected_misses: list[str] = []
    accepted_total = 0
    accepted_ok = 0
    rejected_total = 0
    rejected_caught = 0
    with tempfile.TemporaryDirectory(prefix="ae-selfhost-parity-") as tmp:
        binaries = {
            stage: selfhost_check.build_stage(ae, stage, Path(tmp), args.backend)
            for stage in selfhost_check.STAGES
        }

        def stage_results(path: Path) -> list[tuple[str, bool]]:
            results = []
            for stage in selfhost_check.STAGES:
                result = subprocess.run([str(binaries[stage]), str(path)], cwd=ROOT, capture_output=True)
                results.append((stage, selfhost_check.stage_ok(stage, result)))
            return results

        accepted_total = 0
        for folder in ("tests/run", "examples"):
            for path in sorted((ROOT / folder).glob("*.ae")):
                ref = subprocess.run([str(ae), "check", str(path)], cwd=ROOT, capture_output=True)
                if ref.returncode != 0:
                    continue
                accepted_total += 1
                results = stage_results(path)
                if all(ok for _, ok in results):
                    accepted_ok += 1
                else:
                    accepted_failures.append(f"{path.relative_to(ROOT)}: " + " ".join(f"{s}={'ok' if ok else 'FAIL'}" for s, ok in results))

        rejected_total = 0
        for path in sorted((ROOT / "tests" / "ui").glob("*.ae")):
            ref = subprocess.run([str(ae), "check", str(path)], cwd=ROOT, capture_output=True)
            if ref.returncode == 0:
                continue
            rejected_total += 1
            results = stage_results(path)
            if any(not ok for _, ok in results):
                rejected_caught += 1
            else:
                rejected_misses.append(f"{path.relative_to(ROOT)}: accepted by every stage")

    print(f"selfhost checker parity [{args.backend}]:")
    print(f"  accepted corpus: {accepted_ok}/{accepted_total} pass all stages")
    print(f"  rejected corpus: {rejected_caught}/{rejected_total} rejected by some stage")
    accepted_floor = accepted_total > 0 and accepted_ok * 1000 >= accepted_total * 995
    rejected_floor = rejected_total > 0 and rejected_caught * 100 >= rejected_total * 30
    if accepted_floor and rejected_floor:
        print("  floors met")
        return 0
    for failure in list(accepted_failures) + list(rejected_misses):
        print(f"DIVERGED {failure}")
    return 1


if __name__ == "__main__":
    sys.exit(main())
