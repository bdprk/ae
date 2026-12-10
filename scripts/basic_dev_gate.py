#!/usr/bin/env python3
"""Run the Basic Development Level (BDL) gate end to end.

Creates a disposable workspace, then drives the real `ae` CLI through the
documented quickstart: project scaffolding, run/test/build/fmt/vet, a std/
import from an external project, and a local path dependency with a lockfile.

Usage:
    python3 scripts/basic_dev_gate.py [--ae PATH]
"""
import argparse
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def run(cwd: Path, *args: str, env=None) -> subprocess.CompletedProcess:
    result = subprocess.run(
        [str(args[0]), *map(str, args[1:])],
        cwd=cwd,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env=env,
    )
    if result.returncode != 0:
        raise SystemExit(
            f"FAIL: {' '.join(map(str, args))}\nstdout:\n{result.stdout}\nstderr:\n{result.stderr}"
        )
    return result


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--ae", default=None, help="path to the ae binary")
    args = parser.parse_args()

    ae = Path(args.ae) if args.ae else ROOT / "target" / "release" / ("ae.exe" if os.name == "nt" else "ae")
    ae = ae.resolve()
    if not ae.is_file():
        raise SystemExit(f"ae binary not found: {ae}")

    work = Path(tempfile.mkdtemp(prefix="ae-bdl-"))
    cache = work / "cache"
    env = {**os.environ, "AE_CACHE": str(cache)}
    try:
        version = run(work, ae, "--version", env=env).stdout.strip()
        print(f"PASS version: {version}")

        # 1. Scaffold and drive a fresh package.
        run(work, ae, "new", "hello", env=env)
        hello = work / "hello"
        for rel in ("ae.toml", "src/main.ae", "src/test.ae"):
            assert (hello / rel).is_file(), f"missing scaffold file {rel}"
        print("PASS new scaffolds ae.toml, src/main.ae, src/test.ae")

        out = run(hello, ae, "run", env=env).stdout
        assert "Hello, ae!" in out, out
        out = run(hello, ae, "test", env=env).stdout
        assert "ok: 1 passed" in out, out
        out = run(hello, ae, "test", "test_hello", env=env).stdout
        assert "ok: 1 passed" in out, out
        print("PASS run and test (including a name filter)")

        exe = hello / ("hello.exe" if os.name == "nt" else "hello")
        run(hello, ae, "build", "-o", str(exe), env=env)
        out = run(work, exe).stdout
        assert "Hello, ae!" in out, out
        print("PASS build and execute artifact")

        run(hello, ae, "fmt", "--check", ".", env=env)
        out = run(hello, ae, "vet", env=env).stdout
        assert "vet: ok" in out, out
        print("PASS fmt --check and vet")

        # 1b. init on an existing directory keeps its main and adds the suite.
        existing = work / "existing"
        (existing / "src").mkdir(parents=True)
        (existing / "src/main.ae").write_text(
            'fn main() { print("mine"); }\n', encoding="utf-8"
        )
        run(work, ae, "init", "existing", env=env)
        assert (existing / "ae.toml").is_file()
        assert (existing / "src/test.ae").is_file()
        out = run(existing, ae, "run", env=env).stdout
        assert "mine" in out, out
        print("PASS init keeps an existing main and adds the suite")

        # 2. std/ import from an external project (no std copy).
        run(work, ae, "new", "stdapp", env=env)
        stdapp = work / "stdapp"
        (stdapp / "src/main.ae").write_text(
            'use "std/core/string_utils.ae";\nfn main() { print(pad_left("7", 3, "0")); }\n',
            encoding="utf-8",
        )
        out = run(stdapp, ae, "run", env=env).stdout
        assert "007" in out, out
        print("PASS std/ import resolves from an external project")

        # 2b. Multi-file module import inside a project.
        run(work, ae, "new", "modapp", env=env)
        modapp = work / "modapp"
        (modapp / "src/util.ae").write_text(
            "pub fn twice(x: i64) -> i64 {\n    return x * 2;\n}\n",
            encoding="utf-8",
        )
        (modapp / "src/main.ae").write_text(
            'use "util.ae";\nfn main() { print(twice(21)); }\n',
            encoding="utf-8",
        )
        out = run(modapp, ae, "run", env=env).stdout
        assert "42" in out, out
        print("PASS multi-file module import")

        # 3. Local path dependency + lock + offline build.
        run(work, ae, "new", "calc", env=env)
        (work / "calc/src/lib.ae").write_text(
            "pub fn add(a: i64, b: i64) -> i64 {\n    return a + b;\n}\n",
            encoding="utf-8",
        )
        run(work, ae, "new", "app", env=env)
        app = work / "app"
        run(app, ae, "add", "../calc", env=env)
        (app / "src/main.ae").write_text(
            'use "@calc";\nfn main() { print(add(20, 22)); }\n',
            encoding="utf-8",
        )
        out = run(app, ae, "run", env=env).stdout
        assert "42" in out, out
        run(app, ae, "update", env=env)
        assert (app / "ae.lock").is_file(), "ae update did not write ae.lock"
        out = run(app, ae, "check", "--offline", env=env).stdout
        assert out == "", out
        print("PASS local dependency, lockfile, offline check")

        print("basic-dev: ok")
        return 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
