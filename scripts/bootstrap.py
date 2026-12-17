#!/usr/bin/env python3
"""Reproducible 3-stage bootstrap driver for the self-hosted AE compiler (P7.3).

Stages:
  1. Seed Compile: compiles `selfhost/{lexer,parser,resolver,typechecker,mir,codegen}.ae`
     using the pinned Rust seed `ae` binary into a clean temporary `stage1`
     directory, recording the seed git commit (`git rev-parse HEAD`) and
     SHA-256 hashes of every Stage 1 executable.
  2. Stage Verification: runs the 5 differential parity gates
     (`parser_parity.py`, `resolver_parity.py`, `typechecker_parity.py`,
     `mir_parity.py`, `codegen_parity.py`) and confirms 0 divergences.
  3. Deterministic Artifact Check: compiles a corpus of AE programs twice
     through the Stage 1 `codegen` executable in two clean isolated temporary
     directories, verifying bit-for-bit identical SHA-256 hashes of the emitted
     C11 outputs and identical native execution stdout and exit codes.

Usage:
  python scripts/bootstrap.py [--json <path>] [--backend legacy|pure]
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

SELFHOST_STAGES = [
    "lexer",
    "parser",
    "resolver",
    "typechecker",
    "mir",
    "codegen",
]

PARITY_SCRIPTS = [
    "parser_parity.py",
    "resolver_parity.py",
    "typechecker_parity.py",
    "mir_parity.py",
    "codegen_parity.py",
]

DIVERGED_RE = re.compile(r"(\d+)\s+agreed,\s+(\d+)\s+diverged")


def find_seed_executable() -> Path:
    env_bin = os.environ.get("AE_SEED_BIN", "").strip()
    if env_bin:
        p = Path(env_bin)
        if p.exists():
            return p
        raise FileNotFoundError(f"AE_SEED_BIN does not exist: {p}")

    name = "ae.exe" if os.name == "nt" else "ae"
    legacy = ROOT / "target" / "debug" / name
    if legacy.exists():
        return legacy

    metadata = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        capture_output=True,
        check=True,
        cwd=ROOT,
    )
    target_directory = json.loads(metadata.stdout)["target_directory"]
    candidate = Path(target_directory) / "debug" / name
    if candidate.exists():
        return candidate

    raise FileNotFoundError(
        f"Rust seed binary not found at {candidate}. Run `cargo build --bin ae` first."
    )


def cc_command() -> list[str]:
    raw = os.environ.get("AE_CC", "").strip()
    parts = shlex.split(raw) if raw else ["gcc"]
    if not any(p.startswith("-std=") for p in parts):
        parts.append("-std=c11")
    return parts


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def norm_bytes(b: bytes) -> bytes:
    return b.replace(b"\r\n", b"\n")


def git_rev_parse(short: bool = False) -> str:
    cmd = ["git", "rev-parse"]
    if short:
        cmd.append("--short")
    cmd.append("HEAD")
    res = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    if res.returncode != 0:
        return "unknown"
    return res.stdout.strip()


def load_stage3_corpus() -> list[tuple[str, str]]:
    scripts_dir = str(ROOT / "scripts")
    if scripts_dir not in sys.path:
        sys.path.insert(0, scripts_dir)
    import codegen_parity  # type: ignore

    return list(codegen_parity.CURATED_PROGRAMS)


def run_stage1(
    ae_bin: Path, backend: str, stage1_dir: Path
) -> tuple[bool, dict[str, dict[str, str]]]:
    print("[stage 1] compiling selfhost stages with Rust seed...")
    built: dict[str, dict[str, str]] = {}
    ext = ".exe" if os.name == "nt" else ""

    for stage in SELFHOST_STAGES:
        src = ROOT / "selfhost" / f"{stage}.ae"
        out_bin = stage1_dir / f"{stage}{ext}"
        cmd = [str(ae_bin), "build"]
        if backend == "legacy":
            cmd.append("--legacy")
        elif backend == "pure":
            cmd.append("--pure")
        cmd += [str(src), "-o", str(out_bin)]

        res = subprocess.run(cmd, cwd=ROOT, capture_output=True)
        if res.returncode != 0 or not out_bin.exists():
            sys.stderr.write(f"  FAIL building {src.relative_to(ROOT)}:\n")
            sys.stderr.write(res.stderr.decode("utf-8", "replace"))
            return False, built

        digest = sha256_file(out_bin)
        built[stage] = {
            "source": str(src.relative_to(ROOT)).replace("\\", "/"),
            "binary": str(out_bin),
            "sha256": digest,
        }
        print(f"  {stage}: sha256={digest[:16]}...")

    return True, built


def run_stage2(backend: str) -> tuple[bool, list[dict[str, object]]]:
    print("[stage 2] running differential parity gates...")
    results: list[dict[str, object]] = []
    all_green = True

    for script_name in PARITY_SCRIPTS:
        script_path = ROOT / "scripts" / script_name
        cmd = [sys.executable, str(script_path), backend]
        env = dict(os.environ)
        env["AE_PARITY_CORPUS"] = "0"
        res = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, env=env)
        stdout = res.stdout.strip()
        stderr = res.stderr.strip()

        agreed = None
        diverged = None
        m = DIVERGED_RE.search(stdout)
        if m:
            agreed = int(m.group(1))
            diverged = int(m.group(2))

        passed = res.returncode == 0 and (diverged is None or diverged == 0)
        if not passed:
            all_green = False

        results.append(
            {
                "script": script_name,
                "returncode": res.returncode,
                "passed": passed,
                "agreed": agreed,
                "diverged": diverged,
                "output": stdout,
            }
        )
        status = "PASS" if passed else "FAIL"
        summary_line = stdout.splitlines()[-1] if stdout else f"exit={res.returncode}"
        print(f"  {script_name}: {status} ({summary_line})")
        if not passed and stderr:
            sys.stderr.write(f"    stderr: {stderr}\n")

    return all_green, results


def compile_and_run_once(
    codegen_bin: Path, cc: list[str], work_dir: Path, name: str, src: str
) -> tuple[bool, str, bytes, int, str]:
    ae_file = work_dir / f"{name}.ae"
    c_file = work_dir / f"{name}.c"
    exe_file = work_dir / (f"{name}.exe" if os.name == "nt" else name)

    ae_file.write_text(src, encoding="utf-8")

    emit = subprocess.run([str(codegen_bin), str(ae_file)], cwd=work_dir, capture_output=True)
    if emit.returncode != 0:
        err = emit.stderr.decode("utf-8", "replace")
        return False, "", b"", emit.returncode, f"codegen failed: {err}"

    c_bytes = norm_bytes(emit.stdout)
    c_file.write_bytes(c_bytes)
    c_sha = sha256_bytes(c_bytes)

    cc_res = subprocess.run(
        cc + [str(c_file), "-o", str(exe_file)],
        cwd=work_dir,
        capture_output=True,
    )
    if cc_res.returncode != 0 or not exe_file.exists():
        err = cc_res.stderr.decode("utf-8", "replace")
        return False, c_sha, b"", cc_res.returncode, f"cc failed: {err}"

    run_res = subprocess.run([str(exe_file)], cwd=work_dir, capture_output=True)
    return True, c_sha, norm_bytes(run_res.stdout), run_res.returncode, ""


def run_stage3(
    codegen_bin: Path, cc: list[str], dir_a: Path, dir_b: Path
) -> tuple[bool, list[dict[str, object]]]:
    print("[stage 3] verifying deterministic C11 emission and native execution...")
    corpus = load_stage3_corpus()
    results: list[dict[str, object]] = []
    all_identical = True

    for name, src in corpus:
        ok_a, sha_a, out_a, rc_a, err_a = compile_and_run_once(codegen_bin, cc, dir_a, name, src)
        ok_b, sha_b, out_b, rc_b, err_b = compile_and_run_once(codegen_bin, cc, dir_b, name, src)

        c_identical = ok_a and ok_b and (sha_a == sha_b)
        run_identical = ok_a and ok_b and (out_a == out_b) and (rc_a == rc_b)
        passed = c_identical and run_identical
        if not passed:
            all_identical = False

        results.append(
            {
                "case": name,
                "passed": passed,
                "c_sha256_run1": sha_a,
                "c_sha256_run2": sha_b,
                "c_identical": c_identical,
                "exit_code_run1": rc_a,
                "exit_code_run2": rc_b,
                "stdout_identical": out_a == out_b,
                "error": err_a or err_b,
            }
        )
        status = "PASS" if passed else "FAIL"
        print(f"  {name}: {status} (c_sha256={sha_a[:16]}..., exit={rc_a})")
        if not passed and (err_a or err_b):
            sys.stderr.write(f"    error: {err_a or err_b}\n")

    return all_identical, results


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Reproducible 3-stage bootstrap driver for self-hosted AE."
    )
    parser.add_argument(
        "--json",
        dest="json_path",
        type=Path,
        default=None,
        help="Optional path to write structured JSON bootstrap report.",
    )
    parser.add_argument(
        "--backend",
        choices=["legacy", "pure"],
        default="legacy",
        help="Backend used to build Stage 1 binaries and run Stage 2 parity (default: legacy).",
    )
    args = parser.parse_args()

    try:
        ae_bin = find_seed_executable()
    except (FileNotFoundError, subprocess.CalledProcessError) as exc:
        sys.stderr.write(f"bootstrap: FAIL ({exc})\n")
        return 1

    seed_sha_full = git_rev_parse(short=False)
    seed_sha_short = git_rev_parse(short=True)
    seed_bin_sha = sha256_file(ae_bin)
    cc = cc_command()

    report: dict[str, object] = {
        "seed": {
            "git_commit": seed_sha_full,
            "git_commit_short": seed_sha_short,
            "binary": str(ae_bin),
            "binary_sha256": seed_bin_sha,
            "backend": args.backend,
        },
        "stage1": {},
        "stage2": [],
        "stage3": [],
        "passed": False,
    }

    with tempfile.TemporaryDirectory(prefix="ae-bootstrap-") as tmp:
        tmp_root = Path(tmp)
        stage1_dir = tmp_root / "stage1"
        stage3_dir_a = tmp_root / "stage3_run1"
        stage3_dir_b = tmp_root / "stage3_run2"
        stage1_dir.mkdir(parents=True, exist_ok=True)
        stage3_dir_a.mkdir(parents=True, exist_ok=True)
        stage3_dir_b.mkdir(parents=True, exist_ok=True)

        s1_ok, s1_data = run_stage1(ae_bin, args.backend, stage1_dir)
        report["stage1"] = s1_data
        if not s1_ok:
            if args.json_path:
                args.json_path.parent.mkdir(parents=True, exist_ok=True)
                args.json_path.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
            print(
                f"bootstrap: FAIL (seed={seed_sha_short}, stage1={len(s1_data)}/{len(SELFHOST_STAGES)} built)"
            )
            return 1

        s2_ok, s2_data = run_stage2(args.backend)
        report["stage2"] = s2_data
        s2_passed_count = sum(1 for r in s2_data if r["passed"])

        codegen_bin = Path(s1_data["codegen"]["binary"])
        s3_ok, s3_data = run_stage3(codegen_bin, cc, stage3_dir_a, stage3_dir_b)
        report["stage3"] = s3_data

        overall_ok = s1_ok and s2_ok and s3_ok
        report["passed"] = overall_ok

        if args.json_path:
            args.json_path.parent.mkdir(parents=True, exist_ok=True)
            args.json_path.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")

        if overall_ok:
            print(
                f"bootstrap: PASS (seed={seed_sha_short}, "
                f"stage1={len(s1_data)}/{len(SELFHOST_STAGES)} built, "
                f"parity={s2_passed_count}/{len(PARITY_SCRIPTS)} green, "
                f"stage3=bit-for-bit identical)"
            )
            return 0

        print(
            f"bootstrap: FAIL (seed={seed_sha_short}, "
            f"stage1={len(s1_data)}/{len(SELFHOST_STAGES)} built, "
            f"parity={s2_passed_count}/{len(PARITY_SCRIPTS)} green, "
            f"stage3={'bit-for-bit identical' if s3_ok else 'mismatch'})"
        )
        return 1


if __name__ == "__main__":
    sys.exit(main())
