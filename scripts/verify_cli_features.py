#!/usr/bin/env python3
"""Executable replacement for the verify-ae skill recipes.

Runs the six user-facing CLI feature groups end to end against a real `ae`
binary. Every step asserts the exit code and the observable output; the first
mismatch prints `FAIL <feature>.<step>` and exits 1. The recipes used to live
as six Markdown pages under `.cursor/skills/verify-ae/features/`; this script
is their single source of truth.

Groups:
  project-lifecycle   new/init/run/test/fmt/vet, local path dependency, lockfile
  run-programs        development, release, interpreter, args, exit status
  check-diagnostics   accepted/rejected text and JSON diagnostics
  build-artifacts     native build, artifact run, cache hits, overwrite refusal
  format-source       dirty check, rewrite, idempotence, semantics preserved
  test-suites         passing suite, name filter, failing suite, assert location

Usage:
  python scripts/verify_cli_features.py --ae target/release/ae
  python scripts/verify_cli_features.py --ae ../_cache/ae/target/release/ae --only build-artifacts
  python scripts/verify_cli_features.py --list
  python scripts/verify_cli_features.py --ae ... --evidence evidence/run-1 --keep

Exit codes: 0 all steps pass, 1 a step failed, 2 usage or missing binary.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Dict, List, Optional

FEATURES = [
    "project-lifecycle",
    "run-programs",
    "check-diagnostics",
    "build-artifacts",
    "format-source",
    "test-suites",
]

HELLO = 'fn main() {\n    print("hello, ae");\n    print(6 * 7);\n}\n'
ARGS = 'fn main() {\n    print(len(args()));\n    print(args()[1]);\n}\n'
EXIT7 = "fn main() { exit(7); }\n"
BAD = "fn main() { print(1 + true); }\n"
UGLY = 'fn main(){print("hi");}\n'
CANONICAL = 'fn main() { print("hi"); }\n'
FAIL_SUITE = "fn test_ok() -> i64 { return 0; }\nfn test_bad() -> i64 { return 3; }\n"
ASSERT_SUITE = "fn test_assert() -> i64 { assert(false); return 0; }\n"

BAD_MESSAGE = "arithmetic requires integer operands"
BAD_CODE = "E0203"


class StepFailure(RuntimeError):
    pass


def normalize(text: str) -> str:
    return text.replace("\r\n", "\n")


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8", newline="\n")


def exe_suffix(name: str) -> str:
    return name + ".exe" if os.name == "nt" else name


class Harness:
    def __init__(
        self,
        ae: Path,
        repo: Path,
        work: Path,
        evidence: Optional[Path],
    ) -> None:
        self.ae = ae
        self.repo = repo
        self.work = work
        self.evidence = evidence
        self.env: Dict[str, str] = dict(os.environ)
        self.env["AE_CACHE"] = str(work / "cache")
        self.passed = 0

    def run(
        self,
        label: str,
        args: List[str],
        cwd: Optional[Path] = None,
        expect: Optional[int] = 0,
        extra_env: Optional[Dict[str, str]] = None,
    ) -> subprocess.CompletedProcess:
        cmd = [str(self.ae)] + [str(arg) for arg in args]
        env = dict(self.env)
        if extra_env:
            env.update(extra_env)
        proc = subprocess.run(
            cmd,
            cwd=str(cwd or self.work),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            env=env,
        )
        self._capture(label, cmd, proc)
        if expect is not None and proc.returncode != expect:
            raise StepFailure(
                f"{label}: exit {proc.returncode}, expected {expect}\n"
                f"command: {' '.join(shlex.quote(part) for part in cmd)}\n"
                f"stdout:\n{proc.stdout}\nstderr:\n{proc.stderr}"
            )
        return proc

    def require(self, condition: bool, label: str, detail: str = "") -> None:
        if not condition:
            raise StepFailure(f"{label}: {detail}" if detail else f"{label}: assertion failed")
        print(f"PASS {label}")
        self.passed += 1

    def _capture(self, label: str, cmd: List[str], proc: subprocess.CompletedProcess) -> None:
        if self.evidence is None:
            return
        directory = self.evidence / label.replace(".", "/")
        directory.mkdir(parents=True, exist_ok=True)
        (directory / "command.txt").write_text(
            " ".join(shlex.quote(part) for part in cmd) + "\n", encoding="utf-8"
        )
        (directory / "stdout.txt").write_text(proc.stdout, encoding="utf-8")
        (directory / "stderr.txt").write_text(proc.stderr, encoding="utf-8")
        (directory / "exit.txt").write_text(f"{proc.returncode}\n", encoding="utf-8")


def run_direct(path: Path) -> subprocess.CompletedProcess:
    if os.name != "nt":
        try:
            path.chmod(0o755)
        except OSError:
            pass
    return subprocess.run(
        [str(path)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )


def project_lifecycle(h: Harness) -> None:
    app = h.work / "app"
    h.run("project-lifecycle.new", ["new", "app"], cwd=h.work)
    h.require(
        all((app / rel).is_file() for rel in ("ae.toml", "src/main.ae", "src/test.ae")),
        "project-lifecycle.new.files",
        f"scaffold under {app} is incomplete",
    )

    out = normalize(h.run("project-lifecycle.run", ["run"], cwd=app).stdout)
    h.require("Hello, ae!" in out, "project-lifecycle.run.output", out)

    out = normalize(h.run("project-lifecycle.run-nested", ["run"], cwd=app / "src").stdout)
    h.require("Hello, ae!" in out, "project-lifecycle.run-nested.output", out)

    out = normalize(h.run("project-lifecycle.test", ["test"], cwd=app).stdout)
    h.require("ok: 1 passed" in out, "project-lifecycle.test.output", out)

    out = normalize(h.run("project-lifecycle.test-filter", ["test", "test_hello"], cwd=app).stdout)
    h.require("ok: 1 passed" in out, "project-lifecycle.test-filter.output", out)

    h.run("project-lifecycle.fmt-check", ["fmt", "--check", "."], cwd=app)

    out = normalize(h.run("project-lifecycle.vet", ["vet"], cwd=app).stdout)
    h.require("vet: ok" in out, "project-lifecycle.vet.output", out)

    existing = h.work / "existing"
    write(existing / "src/main.ae", 'fn main() { print("mine"); }\n')
    h.run("project-lifecycle.init", ["init", "existing"], cwd=h.work)
    h.require(
        (existing / "ae.toml").is_file() and (existing / "src/test.ae").is_file(),
        "project-lifecycle.init.files",
        "init did not add the manifest and suite",
    )
    out = normalize(h.run("project-lifecycle.init-run", ["run"], cwd=existing).stdout)
    h.require("mine" in out, "project-lifecycle.init-run.output", out)

    calc = h.work / "calc"
    h.run("project-lifecycle.calc-new", ["new", "calc"], cwd=h.work)
    write(calc / "src/lib.ae", "pub fn add(a: i64, b: i64) -> i64 {\n    return a + b;\n}\n")

    dep_app = h.work / "dep-app"
    h.run("project-lifecycle.dep-new", ["new", "dep-app"], cwd=h.work)
    h.run("project-lifecycle.add", ["add", "../calc"], cwd=dep_app)
    write(dep_app / "src/main.ae", 'use "@calc";\nfn main() { print(add(20, 22)); }\n')

    out = normalize(h.run("project-lifecycle.dep-run", ["run"], cwd=dep_app).stdout)
    h.require("42" in out, "project-lifecycle.dep-run.output", out)

    h.run("project-lifecycle.update", ["update"], cwd=dep_app)
    lock = dep_app / "ae.lock"
    lock_text = lock.read_text(encoding="utf-8", errors="replace") if lock.is_file() else ""
    hashed_line = re.search(
        r"(?m)^(?:manifest|source) [0-9a-f]{64} ", lock_text
    )
    h.require(
        lock.is_file() and "ae-lock-v1" in lock_text and hashed_line is not None,
        "project-lifecycle.lockfile",
        f"ae.lock content:\n{lock_text}",
    )

    dep_exe = dep_app / exe_suffix("dep-app")
    h.run("project-lifecycle.build", ["build", "-o", str(dep_exe)], cwd=dep_app)
    artifact = run_direct(dep_exe)
    h.require("42" in artifact.stdout, "project-lifecycle.build-run", artifact.stdout + artifact.stderr)

    h.run("project-lifecycle.offline", ["check", "--offline"], cwd=dep_app)

    (app / "src/test.ae").unlink()
    out = normalize(h.run("project-lifecycle.no-tests", ["test"], cwd=app).stdout)
    h.require("no test files" in out, "project-lifecycle.no-tests.output", out)


def run_programs(h: Harness) -> None:
    hello = h.work / "hello.ae"
    write(hello, HELLO)

    dev = h.run("run-programs.dev", ["run", str(hello)])
    dev_lines = normalize(dev.stdout).splitlines()
    h.require(
        dev_lines == ["hello, ae", "42"],
        "run-programs.dev.output",
        f"stdout={dev.stdout!r} stderr={dev.stderr!r}",
    )

    release = h.run("run-programs.release", ["run", str(hello), "--release"])
    h.require(
        normalize(release.stdout) == normalize(dev.stdout),
        "run-programs.release.parity",
        release.stdout,
    )

    interp = h.run("run-programs.interp", ["run", str(hello), "--interp"])
    h.require(
        normalize(interp.stdout) == normalize(dev.stdout),
        "run-programs.interp.parity",
        interp.stdout,
    )

    args = h.work / "args.ae"
    write(args, ARGS)
    out = h.run("run-programs.args", ["run", str(args), "--", "alpha", "beta"])
    h.require(
        normalize(out.stdout).splitlines() == ["3", "alpha"],
        "run-programs.args.output",
        out.stdout,
    )

    exit7 = h.work / "exit7.ae"
    write(exit7, EXIT7)
    proc = h.run("run-programs.exit", ["run", str(exit7)], expect=None)
    h.require(proc.returncode == 7, "run-programs.exit.status", f"exit={proc.returncode}")


def check_diagnostics(h: Harness) -> None:
    hello = h.work / "hello.ae"
    if not hello.is_file():
        write(hello, HELLO)

    accepted = h.run("check-diagnostics.accepted-json", ["check", "--json", str(hello)])
    h.require(
        normalize(accepted.stdout).strip() == "[]",
        "check-diagnostics.accepted-json.output",
        accepted.stdout,
    )

    bad = h.work / "bad.ae"
    write(bad, BAD)

    rejected = h.run("check-diagnostics.rejected-json", ["check", "--json", str(bad)], expect=1)
    try:
        diagnostics = json.loads(rejected.stdout)
    except json.JSONDecodeError:
        diagnostics = None
    first = diagnostics[0] if isinstance(diagnostics, list) and diagnostics else None
    h.require(
        isinstance(first, dict)
        and BAD_MESSAGE in str(first.get("message", ""))
        and first.get("code") == BAD_CODE,
        "check-diagnostics.rejected-json.fields",
        rejected.stdout,
    )

    text = h.run("check-diagnostics.rejected-text", ["check", str(bad)], expect=1)
    h.require(
        normalize(text.stdout).strip() == "",
        "check-diagnostics.rejected-text.stdout-empty",
        text.stdout,
    )
    h.require(
        "bad.ae:1:27:" in normalize(text.stderr) and BAD_MESSAGE in normalize(text.stderr),
        "check-diagnostics.rejected-text.position",
        text.stderr,
    )


def build_artifacts(h: Harness) -> None:
    hello = h.work / "hello.ae"
    if not hello.is_file():
        write(hello, HELLO)

    first = h.work / exe_suffix("hello")
    h.run("build-artifacts.build", ["build", str(hello), "-o", str(first)])
    h.require(first.is_file(), "build-artifacts.artifact", f"missing {first}")

    artifact = run_direct(first)
    h.require(
        normalize(artifact.stdout).splitlines() == ["hello, ae", "42"],
        "build-artifacts.artifact-run",
        artifact.stdout + artifact.stderr,
    )

    second = h.work / exe_suffix("hello2")
    cached = h.run(
        "build-artifacts.cache-hit",
        ["build", str(hello), "-o", str(second)],
        extra_env={"AE_TIMINGS": "1"},
    )
    h.require(
        "ae frontend-cache: hit" in cached.stderr and "ae cache: hit" in cached.stderr,
        "build-artifacts.cache-hit.lines",
        cached.stderr,
    )

    artifact2 = run_direct(second)
    h.require(
        normalize(artifact2.stdout) == normalize(artifact.stdout),
        "build-artifacts.cache-hit.parity",
        artifact2.stdout,
    )

    stats = h.run("build-artifacts.stats", ["cache", "stats"])
    entries = re.search(r"entries:\s*(\d+)", normalize(stats.stdout))
    h.require(
        entries is not None and int(entries.group(1)) >= 1,
        "build-artifacts.stats.entries",
        stats.stdout,
    )

    overwrite = h.run(
        "build-artifacts.overwrite-refusal",
        ["build", str(hello), "-o", str(first)],
        expect=None,
    )
    h.require(
        overwrite.returncode != 0
        and "existing files are not overwritten" in overwrite.stderr,
        "build-artifacts.overwrite-refusal.message",
        overwrite.stderr,
    )

    pkg = h.work / "pkg"
    write(
        pkg / "ae.toml",
        '[package]\nname = "pkg-agent"\nversion = "0.1.0"\nedition = "2026"\nae = "1.0.2"\n',
    )
    write(pkg / "src" / "main.ae", HELLO)
    pkg_exe = h.work / exe_suffix("pkg-agent")
    h.run(
        "build-artifacts.package-build",
        ["build", "-o", str(pkg_exe), "--release"],
        cwd=pkg,
    )
    h.require(pkg_exe.is_file(), "build-artifacts.package-build.artifact", f"missing {pkg_exe}")
    pkg_run = run_direct(pkg_exe)
    h.require(
        normalize(pkg_run.stdout).splitlines() == ["hello, ae", "42"],
        "build-artifacts.package-build.run",
        pkg_run.stdout + pkg_run.stderr,
    )
    usage = h.run(
        "build-artifacts.package-build-usage",
        ["build", "--release"],
        cwd=pkg,
        expect=2,
    )
    h.require(
        "panicked" not in usage.stderr and "usage:" in normalize(usage.stderr),
        "build-artifacts.package-build-usage.message",
        usage.stderr,
    )


def format_source(h: Harness) -> None:
    ugly = h.work / "ugly.ae"
    write(ugly, UGLY)

    before = ugly.read_bytes()
    dirty = h.run("format-source.check-dirty", ["fmt", "--check", str(ugly)], expect=1)
    h.require(
        "would reformat" in normalize(dirty.stderr) and ugly.read_bytes() == before,
        "format-source.check-dirty.bytes-unchanged",
        dirty.stderr,
    )

    h.run("format-source.write", ["fmt", str(ugly)])
    h.require(
        ugly.read_bytes() == CANONICAL.encode("utf-8"),
        "format-source.write.canonical",
        repr(ugly.read_bytes()),
    )

    clean = h.run("format-source.check-clean", ["fmt", "--check", str(ugly)])
    h.require(
        normalize(clean.stderr).strip() == "",
        "format-source.check-clean.stderr-empty",
        clean.stderr,
    )

    out = h.run("format-source.run", ["run", str(ugly)])
    h.require("hi" in normalize(out.stdout), "format-source.run.output", out.stdout)


def test_suites(h: Harness) -> None:
    demo = h.repo / "tests_demo" / "strings_test.ae"
    if not demo.is_file():
        raise StepFailure(f"test-suites.fixture: missing {demo}")

    out = normalize(h.run("test-suites.pass", ["test", str(demo)]).stdout)
    h.require(
        "RUN test_concat" in out and "PASS test_concat" in out and "ok: 3 passed" in out,
        "test-suites.pass.output",
        out,
    )

    out = normalize(h.run("test-suites.filter", ["test", str(demo), "test_concat"]).stdout)
    h.require(
        "ok: 1 passed" in out and "test_utf8_len" not in out,
        "test-suites.filter.output",
        out,
    )

    fail = h.work / "fail.ae"
    write(fail, FAIL_SUITE)
    failed = h.run("test-suites.fail", ["test", str(fail)], expect=3)
    h.require(
        "PASS test_ok" in failed.stdout and "FAIL test_bad" in failed.stdout,
        "test-suites.fail.output",
        failed.stdout,
    )

    assert_fail = h.work / "assert_fail.ae"
    write(assert_fail, ASSERT_SUITE)
    assertion = h.run("test-suites.assert", ["test", str(assert_fail)], expect=1)
    h.require(
        "assertion failed" in normalize(assertion.stderr)
        and re.search(r":1:27:", normalize(assertion.stderr)) is not None,
        "test-suites.assert.location",
        assertion.stderr,
    )


RUNNERS = {
    "project-lifecycle": project_lifecycle,
    "run-programs": run_programs,
    "check-diagnostics": check_diagnostics,
    "build-artifacts": build_artifacts,
    "format-source": format_source,
    "test-suites": test_suites,
}


def default_binary(repo: Path) -> Path:
    return repo / "target" / "release" / ("ae.exe" if os.name == "nt" else "ae")


def resolve_binary(raw: Optional[str], repo: Path) -> Path:
    if raw is None:
        candidate = default_binary(repo)
    else:
        candidate = Path(raw)
    if os.name == "nt" and candidate.suffix == "" and candidate.with_suffix(".exe").is_file():
        candidate = candidate.with_suffix(".exe")
    if not candidate.is_file():
        raise SystemExit(
            f"ae binary not found: {candidate}\n"
            "build it first: cargo build --release -p ae\n"
            "then pass --ae <path> (the .cargo config puts it under ../_cache/ae/target/release/)"
        )
    return candidate.resolve()


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Run the AE CLI feature suite.")
    parser.add_argument("--ae", default=None, help="path to the ae binary")
    parser.add_argument("--repo", default=None, help="repository root (default: script parent)")
    parser.add_argument("--only", default=None, help="comma-separated feature groups to run")
    parser.add_argument("--list", action="store_true", help="list feature groups and exit")
    parser.add_argument("--work", default=None, help="workspace directory (default: fresh temp dir)")
    parser.add_argument("--evidence", default=None, help="capture command/stdout/stderr/exit per step")
    parser.add_argument("--keep", action="store_true", help="keep the workspace after a passing run")
    args = parser.parse_args(argv)

    if args.list:
        for feature in FEATURES:
            print(feature)
        return 0

    repo = Path(args.repo).resolve() if args.repo else Path(__file__).resolve().parent.parent
    ae = resolve_binary(args.ae, repo)

    selected = FEATURES
    if args.only:
        selected = [name.strip() for name in args.only.split(",") if name.strip()]
        unknown = [name for name in selected if name not in RUNNERS]
        if unknown:
            raise SystemExit(f"unknown feature group(s): {', '.join(unknown)}")

    if args.work:
        work = Path(args.work).resolve()
        work.mkdir(parents=True, exist_ok=True)
        keep = True
    else:
        work = Path(tempfile.mkdtemp(prefix="ae-verify-"))
        keep = args.keep

    evidence = Path(args.evidence).resolve() if args.evidence else None
    harness = Harness(ae, repo, work, evidence)

    print(f"binary: {ae}")
    print(f"work:   {work}")
    try:
        for name in selected:
            print(f"== {name} ==")
            RUNNERS[name](harness)
    except StepFailure as failure:
        print(f"FAIL {failure}", file=sys.stderr)
        print(f"verify-cli: work directory kept at {work}", file=sys.stderr)
        return 1
    except OSError as error:
        print(f"FAIL {error}", file=sys.stderr)
        print(f"verify-cli: work directory kept at {work}", file=sys.stderr)
        return 1

    print(f"verify-cli: ok ({harness.passed} steps passed)")
    if not keep:
        shutil.rmtree(work, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())