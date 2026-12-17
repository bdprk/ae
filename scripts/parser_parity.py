#!/usr/bin/env python3
"""Differential gate for the self-hosted AE parser (M7.2.02).

Compares the normalized syntax tree produced by `selfhost/parser.ae` (a parser
written in AE itself) against the Rust reference `ae emit-ast`, byte for byte,
over the baseline corpus: every `tests/run/*.ae` fixture, every `examples/*.ae`,
and every `std/**/*.ae` module. The dump format is one line per node, two spaces
of indentation per level, and byte spans (`@ start..end`); a parse failure is a
single `error @ start..end: message` line, so error recovery is compared too.

The AE parser is compiled once to a temporary binary and run per file. Line
endings are normalized (CRLF -> LF) and trailing newlines stripped before
comparison, exactly as `lexer_parity.py` does.

Exit code 0 when every compared file agrees; 1 otherwise.
"""
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BACKEND = sys.argv[1] if len(sys.argv) > 1 else "legacy"
PARSER = ROOT / "selfhost" / "parser.ae"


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


AE = find_executable()


def norm(b: bytes) -> str:
    return b.decode("utf-8", "replace").replace("\r\n", "\n").rstrip("\n")


def main() -> int:
    files = (
        sorted((ROOT / "tests" / "run").glob("*.ae"))
        + sorted((ROOT / "examples").glob("*.ae"))
        + sorted((ROOT / "std").rglob("*.ae"))
        + sorted((ROOT / "selfhost").rglob("*.ae"))
    )
    with tempfile.TemporaryDirectory(prefix="ae-parser-") as tmp:
        binary = Path(tmp) / ("parser.exe" if os.name == "nt" else "parser")
        if BACKEND != "interp":
            build_cmd = [str(AE), "build"]
            if BACKEND == "legacy":
                build_cmd.append("--legacy")
            elif BACKEND == "pure":
                build_cmd.append("--pure")
            build_cmd += [str(PARSER), "-o", str(binary)]
            built = subprocess.run(build_cmd, cwd=ROOT, capture_output=True)
            if built.returncode != 0 or not binary.exists():
                sys.stderr.write("could not build selfhost/parser.ae:\n")
                sys.stderr.write(built.stderr.decode("utf-8", "replace"))
                return 1
        agreed = diverged = rejected = 0
        for f in files:
            ref = subprocess.run([str(AE), "emit-ast", str(f)], cwd=ROOT, capture_output=True)
            if BACKEND == "interp":
                cand = subprocess.run(
                    [str(AE), "run", str(PARSER), "--interp", "--", str(f)],
                    cwd=ROOT, capture_output=True,
                )
            else:
                cand = subprocess.run([str(binary), str(f)], cwd=ROOT, capture_output=True)
            want, got = norm(ref.stdout), norm(cand.stdout)
            if ref.returncode != 0:
                rejected += 1
            if want and want == got:
                agreed += 1
                continue
            diverged += 1
            print(f"DIVERGED {f.relative_to(ROOT)}")
            wl, gl = want.split("\n"), got.split("\n")
            for i in range(max(len(wl), len(gl))):
                w = wl[i] if i < len(wl) else "<none>"
                g = gl[i] if i < len(gl) else "<none>"
                if w != g:
                    print(f"  first diff at line {i + 1}:\n    rust: {w}\n    ae  : {g}")
                    break
        print(
            f"parser parity [{BACKEND}]: {agreed} agreed, {diverged} diverged, "
            f"{rejected} rejected by the reference"
        )
        return 1 if diverged else 0


if __name__ == "__main__":
    sys.exit(main())
