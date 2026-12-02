#!/usr/bin/env python3
"""Downstream corpus gate (S1.D.4): run the pinned packages in tests/legacy.

Each package with an `expected.txt` is built and run through the public CLI;
stdout must match the recorded bytes after CRLF normalization. Packages
without `expected.txt` are libraries and are only built through the package
that consumes them. The corpus pins both the pre-1.0 packages and the
edition-2026 packages (canonical `Vec[T]`/`Map[K, V]` spellings); it is the
migration/downstream smoke the six-week observation window repeats.

Usage:
  python scripts/downstream_corpus.py [--ae <path>]
"""

from __future__ import annotations

import argparse
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CORPUS = ROOT / "tests" / "legacy"


def ae_binary() -> Path:
    name = "ae.exe" if os.name == "nt" else "ae"
    cache = ROOT.parent / "_cache" / "ae" / "target"
    candidates = [
        ROOT / "target" / "debug" / name,
        ROOT / "target" / "release" / name,
        cache / "debug" / name,
        cache / "release" / name,
    ]
    configured = os.environ.get("CARGO_TARGET_DIR")
    if configured:
        candidates.insert(0, Path(configured) / "debug" / name)
        candidates.insert(1, Path(configured) / "release" / name)
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    build = subprocess.run(
        ["cargo", "build", "--locked", "--quiet"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if build.returncode != 0:
        raise SystemExit(f"downstream: cannot build ae:\n{build.stderr}")
    return candidates[0]


def normalize(text: str) -> str:
    return text.replace("\r\n", "\n")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--ae", type=Path, default=None)
    args = parser.parse_args()
    ae = args.ae or ae_binary()
    if not ae.is_file():
        raise SystemExit(f"downstream: ae binary not found: {ae}")

    packages = sorted(path for path in CORPUS.iterdir() if (path / "ae.toml").is_file())
    runnable = [path for path in packages if (path / "expected.txt").is_file()]
    failures: list[str] = []
    passed = 0
    # A fresh cache makes the gate a cold-build check: a cached artifact from
    # an older compiler must not hide an edition/import regression.
    cache = tempfile.TemporaryDirectory(prefix="ae-downstream-")
    env = os.environ.copy()
    env["AE_CACHE"] = cache.name
    for package in runnable:
        expected = normalize((package / "expected.txt").read_text(encoding="utf-8"))
        result = subprocess.run(
            [str(ae), "run", str(package)],
            cwd=package,
            env=env,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        actual = normalize(result.stdout)
        if result.returncode != 0:
            failures.append(
                f"{package.name}: exit {result.returncode}\n"
                f"stderr: {result.stderr.strip() or '<empty>'}"
            )
            continue
        if actual != expected:
            failures.append(
                f"{package.name}: stdout mismatch\n"
                f"--- expected\n{expected}\n--- actual\n{actual}"
            )
            continue
        passed += 1
    cache.cleanup()

    for failure in failures:
        print(failure, file=sys.stderr)
    print(
        f"downstream: {passed}/{len(runnable)} runnable packages passed "
        f"({len(packages)} packages, {len(packages) - len(runnable)} library-only)"
    )
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
