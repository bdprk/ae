#!/usr/bin/env python3
"""Verification helper for the AE compiler CLI.

Subcommands:
  doctor    Read-only health check: binary exists, `--version --json` answers
            with name "ae" (and the expected version when given).
  exec      Run `ae <args...>` and capture command/stdout/stderr/exit under
            the evidence directory.
  artifact  Fingerprint a built artifact (sha256, byte size) into evidence.

Run with `py -3` on Windows.
"""
import argparse
import hashlib
import json
import shlex
import subprocess
import sys
from pathlib import Path


def run_version(binary: Path):
    return subprocess.run(
        [str(binary), "--version", "--json"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )


def cmd_doctor(args) -> int:
    binary = Path(args.ae)
    if not binary.is_file():
        print(json.dumps({"ok": False, "error": f"binary not found: {binary}"}))
        return 1
    proc = run_version(binary)
    try:
        info = json.loads(proc.stdout.strip())
    except json.JSONDecodeError:
        info = None
    ok = proc.returncode == 0 and isinstance(info, dict) and info.get("name") == "ae"
    if args.expect_version:
        ok = ok and isinstance(info, dict) and info.get("version") == args.expect_version
    print(
        json.dumps(
            {
                "ok": bool(ok),
                "binary": str(binary.resolve()),
                "exit": proc.returncode,
                "version": info,
            },
            indent=2,
        )
    )
    return 0 if ok else 1


def cmd_exec(args) -> int:
    evidence = Path(args.evidence)
    evidence.mkdir(parents=True, exist_ok=True)
    ae = str(Path(args.ae))
    cmd = [ae] + list(args.rest)
    (evidence / "command.txt").write_text(
        " ".join(shlex.quote(part) for part in cmd) + "\n", encoding="utf-8"
    )
    proc = subprocess.run(
        cmd,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    (evidence / "stdout.txt").write_text(proc.stdout, encoding="utf-8")
    (evidence / "stderr.txt").write_text(proc.stderr, encoding="utf-8")
    (evidence / "exit.txt").write_text(f"{proc.returncode}\n", encoding="utf-8")
    if args.name:
        (evidence / "name.txt").write_text(args.name + "\n", encoding="utf-8")
    print(f"exit={proc.returncode}")
    if proc.stdout:
        print("stdout:")
        print(proc.stdout.rstrip("\n"))
    if proc.stderr:
        print("stderr:")
        print(proc.stderr.rstrip("\n"))
    return proc.returncode


def cmd_artifact(args) -> int:
    evidence = Path(args.evidence)
    evidence.mkdir(parents=True, exist_ok=True)
    artifact = Path(args.file)
    if not artifact.is_file():
        print(json.dumps({"ok": False, "error": f"artifact not found: {artifact}"}))
        return 1
    data = artifact.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    (evidence / "artifact.txt").write_text(
        f"file={artifact.resolve()}\nbytes={len(data)}\nsha256={digest}\n",
        encoding="utf-8",
    )
    print(json.dumps({"ok": True, "file": str(artifact.resolve()), "bytes": len(data), "sha256": digest}))
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    doctor = sub.add_parser("doctor", help="read-only binary health check")
    doctor.add_argument("--ae", required=True, help="path to the ae binary")
    doctor.add_argument("--expect-version", default=None, help="expected version string")
    doctor.set_defaults(func=cmd_doctor)

    ex = sub.add_parser("exec", help="run ae and capture evidence")
    ex.add_argument("--ae", required=True, help="path to the ae binary")
    ex.add_argument("--evidence", required=True, help="evidence directory for this step")
    ex.add_argument("--name", default=None, help="optional label written to name.txt")
    ex.add_argument("rest", nargs=argparse.REMAINDER, help="arguments passed to ae (after --)")
    ex.set_defaults(func=cmd_exec)

    art = sub.add_parser("artifact", help="fingerprint a built artifact")
    art.add_argument("--evidence", required=True, help="evidence directory")
    art.add_argument("--file", required=True, help="artifact path")
    art.set_defaults(func=cmd_artifact)

    args = parser.parse_args()
    rest = getattr(args, "rest", None)
    if rest and rest[0] == "--":
        args.rest = rest[1:]
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
