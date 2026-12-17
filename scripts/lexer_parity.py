#!/usr/bin/env python3
"""Differential gate for the self-hosted AE lexer (M7.2.01).

Compares the token stream produced by `selfhost/lexer.ae` (a lexer written in
AE itself) against the Rust reference `ae emit-tokens`, byte for byte, over the
baseline corpus: every `tests/run/*.ae` fixture, every `examples/*.ae`, every
`std/**/*.ae` module and every `selfhost/**/*.ae` source (651 files at the time
of writing). The dump format is one line per token —
`kind value @ line:column offset..end` — ending with `Eof`; values carry Rust's
debug escapes and floats use Rust's `{:?}` spelling.

The AE lexer is compiled once to a temporary binary and run per file. Line
endings are normalised (CRLF -> LF) and the single trailing newline is stripped
before comparison, exactly as the interpreter parity gate does.

Exit code 0 when every compared file agrees; 1 otherwise.
"""
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BACKEND = sys.argv[1] if len(sys.argv) > 1 else "legacy"
LEXER = ROOT / "selfhost" / "lexer.ae"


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
    with tempfile.TemporaryDirectory(prefix="ae-lexer-") as tmp:
        binary = Path(tmp) / ("lexer.exe" if os.name == "nt" else "lexer")
        if BACKEND != "interp":
            build_cmd = [str(AE), "build"]
            if BACKEND == "legacy":
                build_cmd.append("--legacy")
            elif BACKEND == "pure":
                build_cmd.append("--pure")
            build_cmd += [str(LEXER), "-o", str(binary)]
            built = subprocess.run(build_cmd, cwd=ROOT, capture_output=True)
            if built.returncode != 0 or not binary.exists():
                sys.stderr.write("could not build selfhost/lexer.ae:\n")
                sys.stderr.write(built.stderr.decode("utf-8", "replace"))
                return 1
        agreed = diverged = skipped = 0
        for f in files:
            ref = subprocess.run([str(AE), "emit-tokens", str(f)], cwd=ROOT, capture_output=True)
            if ref.returncode != 0:
                # The reference itself rejects the source; nothing to compare.
                skipped += 1
                continue
            if BACKEND == "interp":
                cand = subprocess.run(
                    [str(AE), "run", str(LEXER), "--interp", "--", str(f)],
                    cwd=ROOT, capture_output=True,
                )
            else:
                cand = subprocess.run([str(binary), str(f)], cwd=ROOT, capture_output=True)
            if cand.returncode != 0:
                diverged += 1
                print(f"DIVERGED {f.relative_to(ROOT)}: AE lexer exited {cand.returncode}")
                print("  stderr:", norm(cand.stderr)[:200])
                continue
            want, got = norm(ref.stdout), norm(cand.stdout)
            if want == got:
                agreed += 1
            else:
                diverged += 1
                print(f"DIVERGED {f.relative_to(ROOT)}")
                wl, gl = want.split("\n"), got.split("\n")
                for i in range(max(len(wl), len(gl))):
                    w = wl[i] if i < len(wl) else "<none>"
                    g = gl[i] if i < len(gl) else "<none>"
                    if w != g:
                        print(f"  first diff at line {i + 1}:\n    rust: {w}\n    ae  : {g}")
                        break
        print(f"lexer parity [{BACKEND}]: {agreed} agreed, {diverged} diverged, {skipped} skipped")
        return 1 if diverged else 0


if __name__ == "__main__":
    sys.exit(main())
