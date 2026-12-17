#!/usr/bin/env python3
"""Run the AE-written parser, resolver, typechecker and MIR stages on one program.

The four stages are ordinary AE programs under `selfhost/`. This driver builds
them with the Rust seed compiler once and runs them in order, so a file can be
checked without going through the Rust checker front end.
"""
from __future__ import annotations

import argparse
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
STAGES = ("parser", "resolver", "typechecker", "mir")


def find_ae(explicit: str | None) -> Path:
    if explicit:
        path = Path(explicit)
        if not path.exists():
            raise SystemExit(f"ae binary not found: {path}")
        return path
    name = "ae.exe" if os.name == "nt" else "ae"
    candidate = ROOT / "target" / "debug" / name
    if candidate.exists():
        return candidate
    return ROOT.parent / "_cache" / "ae" / "target" / "debug" / name


def build_stage(ae: Path, stage: str, out_dir: Path, backend: str) -> Path:
    out = out_dir / (stage + (".exe" if os.name == "nt" else ""))
    cmd = [str(ae), "build"]
    if backend == "legacy":
        cmd.append("--legacy")
    elif backend == "pure":
        cmd.append("--pure")
    cmd += [str(ROOT / "selfhost" / f"{stage}.ae"), "-o", str(out)]
    built = subprocess.run(cmd, cwd=ROOT, capture_output=True)
    if built.returncode != 0 or not out.exists():
        sys.stderr.write(built.stderr.decode("utf-8", "replace"))
        raise SystemExit(f"could not build selfhost/{stage}.ae")
    return out


def stage_ok(stage: str, result: subprocess.CompletedProcess[bytes]) -> bool:
    if result.returncode != 0:
        return False
    text = result.stdout.decode("utf-8", "replace").replace("\r\n", "\n")
    if stage != "parser" and "diagnostics:" in text:
        _, _, diagnostics = text.partition("diagnostics:")
        return diagnostics.strip() == "none"
    return True


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", help="AE source files to check")
    parser.add_argument("--ae", help="Rust seed compiler binary")
    parser.add_argument("--backend", choices=["legacy", "pure"], default="pure")
    args = parser.parse_args()

    ae = find_ae(args.ae)
    failed = False
    with tempfile.TemporaryDirectory(prefix="ae-selfhost-check-") as tmp:
        binaries = {stage: build_stage(ae, stage, Path(tmp), args.backend) for stage in STAGES}
        for source in args.files:
            path = Path(source)
            if not path.exists():
                print(f"{source}: missing")
                failed = True
                continue
            results = []
            for stage in STAGES:
                result = subprocess.run([str(binaries[stage]), str(path)], cwd=ROOT, capture_output=True)
                ok = stage_ok(stage, result)
                results.append(f"{stage}={'ok' if ok else 'FAIL'}")
                if not ok:
                    failed = True
                    output = result.stdout.decode("utf-8", "replace")
                    if output.strip():
                        print(output.rstrip())
                    error = result.stderr.decode("utf-8", "replace").strip()
                    if error:
                        print(error)
            print(f"{source}: " + " ".join(results))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
