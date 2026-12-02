"""Reproducible interleaved legacy-vs-pure-MIR benchmark harness (P8.1).

Compiles every workload in `bench/suite/*.ae` with both legacy (`ae build`, -O2
default) and pure-MIR (`ae build --pure`, -O2 default), verifies byte-for-byte
stdout parity before timing, and runs interleaved warmup + measured iterations.

Python 3 stdlib only.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SUITE_DIR = ROOT / "bench" / "suite"


def resolve_ae_binary(explicit: str | None) -> Path:
    """Locate the `ae` compiler binary."""
    if explicit:
        path = Path(explicit)
        if not path.is_file():
            raise FileNotFoundError(f"ae binary not found: {path}")
        return path
    suffix = ".exe" if os.name == "nt" else ""
    for candidate in (
        ROOT / "target" / "release" / f"ae{suffix}",
        ROOT / "target" / "debug" / f"ae{suffix}",
    ):
        if candidate.is_file():
            return candidate
    found = shutil.which("ae")
    if found:
        return Path(found)
    raise FileNotFoundError(
        "Could not locate `ae` binary in target/release, target/debug, or PATH. "
        "Build it with `cargo build --release --locked` or pass --ae <path>."
    )


def query_ae_version(ae_bin: Path) -> str:
    """Return the first line of `ae version` output."""
    res = subprocess.run(
        [str(ae_bin), "version"],
        capture_output=True,
        text=True,
        check=True,
    )
    lines = res.stdout.strip().splitlines()
    return lines[0] if lines else "unknown"


def percentile_ms(samples: list[float], pct: float) -> float:
    """Compute linear-interpolated percentile (0-100) from non-empty samples."""
    ordered = sorted(samples)
    if len(ordered) == 1:
        return ordered[0]
    pos = (len(ordered) - 1) * (pct / 100.0)
    lo = math.floor(pos)
    hi = math.ceil(pos)
    if lo == hi:
        return ordered[lo]
    frac = pos - lo
    return ordered[lo] + (ordered[hi] - ordered[lo]) * frac


def compile_workload(
    ae_bin: Path,
    source: Path,
    output_exe: Path,
    pure: bool,
) -> int:
    """Compile a single `.ae` workload at -O2 (default for `ae build`) and return binary size."""
    cmd = [str(ae_bin), "build", str(source), "-o", str(output_exe)]
    if pure:
        cmd.append("--pure")
    res = subprocess.run(cmd, capture_output=True, text=True)
    if res.returncode != 0:
        mode = "pure-MIR" if pure else "legacy"
        raise RuntimeError(
            f"Compilation failed ({mode}) for {source.name}:\n{res.stderr or res.stdout}"
        )
    return output_exe.stat().st_size


def run_once(exe: Path) -> tuple[float, bytes]:
    """Execute compiled binary once, returning (wall_ms, raw_stdout)."""
    t0 = time.perf_counter_ns()
    res = subprocess.run([str(exe)], capture_output=True)
    elapsed_ms = (time.perf_counter_ns() - t0) / 1_000_000.0
    if res.returncode != 0:
        raise RuntimeError(
            f"Execution failed for {exe.name} (exit {res.returncode}):\n"
            f"{res.stderr.decode(errors='replace')}"
        )
    return elapsed_ms, res.stdout


def verify_parity(legacy_exe: Path, pure_exe: Path, workload_name: str) -> bytes:
    """Run both binaries once and verify byte-for-byte stdout parity."""
    _, legacy_out = run_once(legacy_exe)
    _, pure_out = run_once(pure_exe)
    if legacy_out != pure_out:
        raise AssertionError(
            f"Stdout parity mismatch for {workload_name}:\n"
            f"  legacy ({len(legacy_out)} bytes): {legacy_out!r}\n"
            f"  pure   ({len(pure_out)} bytes): {pure_out!r}"
        )
    return legacy_out


def benchmark_workload(
    ae_bin: Path,
    source: Path,
    work_dir: Path,
    warmup: int,
    iterations: int,
) -> dict:
    """Compile, parity-check, and interleaved-benchmark one workload."""
    name = source.stem
    suffix = ".exe" if os.name == "nt" else ""
    legacy_exe = work_dir / f"{name}_legacy{suffix}"
    pure_exe = work_dir / f"{name}_pure{suffix}"

    legacy_size = compile_workload(ae_bin, source, legacy_exe, pure=False)
    pure_size = compile_workload(ae_bin, source, pure_exe, pure=True)
    expected_stdout = verify_parity(legacy_exe, pure_exe, name)

    for r in range(warmup):
        order = ("legacy", "pure") if r % 2 == 0 else ("pure", "legacy")
        for mode in order:
            exe = legacy_exe if mode == "legacy" else pure_exe
            _, out = run_once(exe)
            if out != expected_stdout:
                raise AssertionError(f"Warmup stdout drift on {name} ({mode})")

    legacy_samples: list[float] = []
    pure_samples: list[float] = []
    for r in range(iterations):
        order = ("legacy", "pure") if r % 2 == 0 else ("pure", "legacy")
        for mode in order:
            exe = legacy_exe if mode == "legacy" else pure_exe
            ms, out = run_once(exe)
            if out != expected_stdout:
                raise AssertionError(f"Measured stdout drift on {name} ({mode}, iter {r})")
            if mode == "legacy":
                legacy_samples.append(ms)
            else:
                pure_samples.append(ms)

    legacy_med = statistics.median(legacy_samples)
    pure_med = statistics.median(pure_samples)
    legacy_p95 = percentile_ms(legacy_samples, 95.0)
    pure_p95 = percentile_ms(pure_samples, 95.0)
    speedup = (legacy_med / pure_med) if pure_med > 0 else 0.0

    return {
        "workload": name,
        "source": str(source.relative_to(ROOT)).replace("\\", "/"),
        "parity": True,
        "stdout_sha256": hashlib.sha256(expected_stdout).hexdigest(),
        "stdout_bytes": len(expected_stdout),
        "legacy": {
            "median_ms": round(legacy_med, 3),
            "p95_ms": round(legacy_p95, 3),
            "samples_ms": [round(x, 3) for x in legacy_samples],
            "binary_bytes": legacy_size,
        },
        "pure": {
            "median_ms": round(pure_med, 3),
            "p95_ms": round(pure_p95, 3),
            "samples_ms": [round(x, 3) for x in pure_samples],
            "binary_bytes": pure_size,
        },
        "speedup_legacy_over_pure": round(speedup, 4),
    }


def format_markdown_report(report: dict) -> str:
    """Render the full benchmark report as Markdown."""
    env = report["environment"]
    lines = [
        "# Legacy vs Pure-MIR Comparative Benchmark Report",
        "",
        f"- **Timestamp (UTC)**: `{report['timestamp_utc']}`",
        f"- **ae version**: `{env['ae_version']}`",
        f"- **OS**: `{env['os']} ({env['platform']})`",
        f"- **CPU / Arch**: `{env['machine']}` / `{env['processor']}`",
        f"- **Python**: `{env['python_version']}`",
        f"- **Warmup / Iterations**: `{report['warmup']}` / `{report['iterations']}`",
        "",
        "| Workload | Parity | Legacy Med (ms) | Legacy p95 (ms) | Pure Med (ms) | Pure p95 (ms) | Speedup (leg/pure) | Legacy Size (B) | Pure Size (B) |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for r in report["results"]:
        leg = r["legacy"]
        pur = r["pure"]
        parity_str = "PASS" if r["parity"] else "FAIL"
        lines.append(
            f"| {r['workload']} | {parity_str} | "
            f"{leg['median_ms']:.2f} | {leg['p95_ms']:.2f} | "
            f"{pur['median_ms']:.2f} | {pur['p95_ms']:.2f} | "
            f"{r['speedup_legacy_over_pure']:.3f}x | "
            f"{leg['binary_bytes']} | {pur['binary_bytes']} |"
        )
    lines.append("")
    return "\n".join(lines)


def print_summary_table(report: dict) -> None:
    """Print a compact summary table to stdout."""
    env = report["environment"]
    print(f"ae version: {env['ae_version']}")
    print(f"platform:   {env['platform']} ({env['machine']})")
    print(f"python:     {env['python_version']}")
    print(f"iterations: {report['iterations']} (warmup={report['warmup']})")
    print()
    header = (
        f"{'Workload':<14} {'Parity':<7} {'LegMed(ms)':>10} {'LegP95(ms)':>10} "
        f"{'PureMed(ms)':>11} {'PureP95(ms)':>11} {'Speedup':>9} {'LegSize':>9} {'PureSize':>9}"
    )
    print(header)
    print("-" * len(header))
    for r in report["results"]:
        leg = r["legacy"]
        pur = r["pure"]
        parity = "PASS" if r["parity"] else "FAIL"
        print(
            f"{r['workload']:<14} {parity:<7} {leg['median_ms']:>10.2f} {leg['p95_ms']:>10.2f} "
            f"{pur['median_ms']:>11.2f} {pur['p95_ms']:>11.2f} "
            f"{r['speedup_legacy_over_pure']:>8.3f}x "
            f"{leg['binary_bytes']:>9} {pur['binary_bytes']:>9}"
        )


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Run interleaved legacy vs pure-MIR benchmarks on bench/suite/*.ae."
    )
    parser.add_argument(
        "--iterations",
        type=int,
        default=5,
        help="Number of measured interleaved iterations per workload (default: 5).",
    )
    parser.add_argument(
        "--warmup",
        type=int,
        default=1,
        help="Number of interleaved warmup iterations per workload (default: 1).",
    )
    parser.add_argument(
        "--ae",
        type=str,
        default=None,
        help="Explicit path to the `ae` compiler binary.",
    )
    parser.add_argument(
        "--json",
        type=str,
        default=None,
        help="Write full JSON report to this path.",
    )
    parser.add_argument(
        "--markdown",
        type=str,
        default=None,
        help="Write Markdown report table to this path.",
    )
    args = parser.parse_args(argv)
    if args.iterations < 1:
        parser.error("--iterations must be >= 1")
    if args.warmup < 0:
        parser.error("--warmup must be >= 0")
    return args


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    ae_bin = resolve_ae_binary(args.ae)
    sources = sorted(SUITE_DIR.glob("*.ae"))
    if not sources:
        raise FileNotFoundError(f"No .ae workloads found in {SUITE_DIR}")

    report = {
        "timestamp_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "warmup": args.warmup,
        "iterations": args.iterations,
        "environment": {
            "os": f"{platform.system()} {platform.release()}",
            "platform": platform.platform(),
            "machine": platform.machine(),
            "processor": platform.processor(),
            "python_version": platform.python_version(),
            "ae_version": query_ae_version(ae_bin),
        },
        "results": [],
    }

    with tempfile.TemporaryDirectory(prefix="ae-bench-compare-") as tmp:
        work_dir = Path(tmp)
        for src in sources:
            res = benchmark_workload(ae_bin, src, work_dir, args.warmup, args.iterations)
            report["results"].append(res)

    print_summary_table(report)

    if args.json:
        json_path = Path(args.json)
        json_path.parent.mkdir(parents=True, exist_ok=True)
        json_path.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")

    if args.markdown:
        md_path = Path(args.markdown)
        md_path.parent.mkdir(parents=True, exist_ok=True)
        md_path.write_text(format_markdown_report(report), encoding="utf-8")

    return 0


if __name__ == "__main__":
    sys.exit(main())
