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

RUST_REFERENCE_SOURCES: dict[str, str] = {
    "fib_compute": """\
fn fib(n: i64) -> i64 {
    if n < 2 {
        return n;
    }
    fib(n - 1) + fib(n - 2)
}

fn mix(acc: i64, val: i64) -> i64 {
    ((acc * 1315423911) + val) % 2147483647
}

fn main() {
    let mut base: i64 = 35;
    if std::env::args().len() > 100 {
        base = 1;
    }

    let mut results: Vec<i64> = Vec::new();
    for i in 0..6_i64 {
        let d = base - (i % 3);
        results.push(fib(d));
    }

    let mut checksum: i64 = 17;
    for r in &results {
        checksum = mix(checksum, *r);
    }

    let mut iter_acc: i64 = 0;
    for k in 0..200000_i64 {
        iter_acc = (iter_acc + (k * 7 + 3) % 997) % 1000000007;
    }
    checksum = mix(checksum, iter_acc);

    println!("workload=fib_compute");
    println!("count={}", results.len());
    println!("checksum={}", checksum);
}
""",
    "map_alloc": """\
use std::collections::HashMap;

fn main() {
    let mut counts: HashMap<String, i64> = HashMap::new();
    let mut ring: Vec<i64> = Vec::new();
    for i in 0..256_i64 {
        ring.push(i * 3 + 1);
    }

    let mut x: i64 = 1234567;
    let draws: i64 = 300000;
    let key_space: i64 = 4096;

    for j in 0..draws {
        x = (x * 48271) % 2147483647;
        let bucket = x % key_space;
        let key = format!("k{}", bucket);
        match counts.get_mut(&key) {
            Some(n) => {
                *n += 1;
            }
            None => {
                counts.insert(key, 1);
            }
        }
        let idx = (j % 256) as usize;
        ring[idx] = (ring[idx] + bucket) % 1000000007;
    }

    let mut checksum: i64 = 0;
    for i in 0..key_space {
        let key = format!("k{}", i);
        if let Some(&n) = counts.get(&key) {
            checksum = (checksum + n * (i + 1)) % 2147483647;
        }
    }

    for v in &ring {
        checksum = (checksum + *v) % 2147483647;
    }

    println!("workload=map_alloc");
    println!("draws={}", draws);
    println!("distinct={}", counts.len());
    println!("checksum={}", checksum);
}
""",
    "text_scan": """\
fn build_line(idx: i64) -> String {
    let tag = if idx % 3 == 0 {
        "INFO"
    } else if idx % 3 == 1 {
        "WARN"
    } else {
        "ERR "
    };
    format!(
        "  {} mod_{} latency={}ms ok  ",
        tag,
        idx % 64,
        (idx * 17) % 500
    )
}

fn main() {
    let mut raw_lines: Vec<String> = Vec::new();
    let line_count: i64 = 45000;
    for i in 0..line_count {
        raw_lines.push(build_line(i));
    }

    let mut total_bytes: i64 = 0;
    let mut total_tokens: i64 = 0;
    let mut warn_lines: i64 = 0;
    let mut checksum: i64 = 0;

    for line in &raw_lines {
        let cleaned = line.trim();
        total_bytes += cleaned.len() as i64;
        if cleaned.starts_with("WARN") {
            warn_lines += 1;
        }
        let tokens: Vec<&str> = cleaned.split(' ').collect();
        total_tokens += tokens.len() as i64;
        for (tok_idx, tok) in tokens.iter().enumerate() {
            let tlen = tok.len() as i64;
            if tlen > 0 {
                checksum = (checksum + tlen * ((tok_idx as i64) + 1)) % 2147483647;
                if tok.contains("latency=") {
                    checksum = (checksum + 13) % 2147483647;
                }
            }
        }
    }

    println!("workload=text_scan");
    println!("lines={}", raw_lines.len());
    println!("bytes={}", total_bytes);
    println!("tokens={}", total_tokens);
    println!("warns={}", warn_lines);
    println!("checksum={}", checksum);
}
""",
}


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


def query_rustc_version(rustc_bin: str) -> str:
    """Return the first line of `rustc --version` output."""
    res = subprocess.run(
        [rustc_bin, "--version"],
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


def compile_rust_workload(
    rustc_bin: str,
    workload_name: str,
    rs_source_path: Path,
    output_exe: Path,
) -> int:
    """Write and compile a Rust -O reference workload, returning binary size."""
    rs_source_path.write_text(RUST_REFERENCE_SOURCES[workload_name], encoding="utf-8")
    res = subprocess.run(
        [rustc_bin, "-O", str(rs_source_path), "-o", str(output_exe)],
        capture_output=True,
        text=True,
    )
    if res.returncode != 0:
        raise RuntimeError(
            f"Rust compilation failed for {workload_name}:\n{res.stderr or res.stdout}"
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
    rustc_bin: str | None = None,
) -> dict:
    """Compile, parity-check, and interleaved-benchmark one workload."""
    name = source.stem
    suffix = ".exe" if os.name == "nt" else ""
    legacy_exe = work_dir / f"{name}_legacy{suffix}"
    pure_exe = work_dir / f"{name}_pure{suffix}"

    legacy_size = compile_workload(ae_bin, source, legacy_exe, pure=False)
    pure_size = compile_workload(ae_bin, source, pure_exe, pure=True)
    expected_stdout = verify_parity(legacy_exe, pure_exe, name)

    expected_stdout_norm = expected_stdout.replace(b"\r\n", b"\n")
    exes: dict[str, Path] = {"legacy": legacy_exe, "pure": pure_exe}
    rust_size: int | None = None
    if rustc_bin and name in RUST_REFERENCE_SOURCES:
        rs_src = work_dir / f"{name}_ref.rs"
        rust_exe = work_dir / f"{name}_rustc{suffix}"
        rust_size = compile_rust_workload(rustc_bin, name, rs_src, rust_exe)
        _, rust_out = run_once(rust_exe)
        if rust_out.replace(b"\r\n", b"\n") != expected_stdout_norm:
            raise AssertionError(
                f"Rust reference stdout parity mismatch for {name}:\n"
                f"  ae    ({len(expected_stdout)} bytes): {expected_stdout!r}\n"
                f"  rustc ({len(rust_out)} bytes): {rust_out!r}"
            )
        exes["rustc"] = rust_exe

    base_modes = tuple(exes.keys())
    num_modes = len(base_modes)

    for r in range(warmup):
        shift = r % num_modes
        order = base_modes[shift:] + base_modes[:shift]
        for mode in order:
            _, out = run_once(exes[mode])
            expected = expected_stdout_norm if mode == "rustc" else expected_stdout
            actual = out.replace(b"\r\n", b"\n") if mode == "rustc" else out
            if actual != expected:
                raise AssertionError(f"Warmup stdout drift on {name} ({mode})")

    samples: dict[str, list[float]] = {mode: [] for mode in base_modes}
    for r in range(iterations):
        shift = r % num_modes
        order = base_modes[shift:] + base_modes[:shift]
        for mode in order:
            ms, out = run_once(exes[mode])
            expected = expected_stdout_norm if mode == "rustc" else expected_stdout
            actual = out.replace(b"\r\n", b"\n") if mode == "rustc" else out
            if actual != expected:
                raise AssertionError(f"Measured stdout drift on {name} ({mode}, iter {r})")
            samples[mode].append(ms)

    legacy_samples = samples["legacy"]
    pure_samples = samples["pure"]
    legacy_med = statistics.median(legacy_samples)
    pure_med = statistics.median(pure_samples)
    legacy_p95 = percentile_ms(legacy_samples, 95.0)
    pure_p95 = percentile_ms(pure_samples, 95.0)
    speedup = (legacy_med / pure_med) if pure_med > 0 else 0.0

    result: dict = {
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

    if "rustc" in samples and rust_size is not None:
        rust_samples = samples["rustc"]
        rust_med = statistics.median(rust_samples)
        rust_p95 = percentile_ms(rust_samples, 95.0)
        ratio_pure_over_rust = (pure_med / rust_med) if rust_med > 0 else 0.0
        result["rustc"] = {
            "median_ms": round(rust_med, 3),
            "p95_ms": round(rust_p95, 3),
            "samples_ms": [round(x, 3) for x in rust_samples],
            "binary_bytes": rust_size,
        }
        result["ratio_pure_over_rustc"] = round(ratio_pure_over_rust, 4)

    return result


def format_markdown_report(report: dict) -> str:
    """Render the full benchmark report as Markdown."""
    env = report["environment"]
    has_rustc = any("rustc" in r for r in report["results"])
    title = (
        "# Legacy vs Pure-MIR vs Rust (`rustc -O`) Comparative Benchmark Report"
        if has_rustc
        else "# Legacy vs Pure-MIR Comparative Benchmark Report"
    )
    lines = [
        title,
        "",
        "## Environment & Methodology",
        "",
        f"- **Timestamp (UTC)**: `{report['timestamp_utc']}`",
        f"- **ae version**: `{env['ae_version']}`",
    ]
    if env.get("rustc_version"):
        lines.append(f"- **rustc version**: `{env['rustc_version']}` (compiled with `-O`)")
    lines.extend([
        f"- **OS**: `{env['os']} ({env['platform']})`",
        f"- **CPU / Arch**: `{env['machine']}` / `{env['processor']}`",
        f"- **Python**: `{env['python_version']}`",
        f"- **Sample Size**: `{report['iterations']}` measured iterations (`{report['warmup']}` warmup), interleaved execution",
        "",
        "## Results",
        "",
    ])

    if has_rustc:
        lines.extend([
            "| Workload | Parity | Legacy Med (ms) | Legacy p95 (ms) | Pure Med (ms) | Pure p95 (ms) | Speedup (leg/pure) | Rust Med (ms) | Rust p95 (ms) | Pure/Rust | Legacy Size (B) | Pure Size (B) | Rust Size (B) |",
            "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
        ])
        for r in report["results"]:
            leg = r["legacy"]
            pur = r["pure"]
            parity_str = "PASS" if r["parity"] else "FAIL"
            if "rustc" in r:
                rst = r["rustc"]
                rust_cols = (
                    f"{rst['median_ms']:.2f} | {rst['p95_ms']:.2f} | "
                    f"{r['ratio_pure_over_rustc']:.3f}x"
                )
                rust_size = str(rst["binary_bytes"])
            else:
                rust_cols = "N/A | N/A | N/A"
                rust_size = "N/A"
            lines.append(
                f"| {r['workload']} | {parity_str} | "
                f"{leg['median_ms']:.2f} | {leg['p95_ms']:.2f} | "
                f"{pur['median_ms']:.2f} | {pur['p95_ms']:.2f} | "
                f"{r['speedup_legacy_over_pure']:.3f}x | "
                f"{rust_cols} | "
                f"{leg['binary_bytes']} | {pur['binary_bytes']} | {rust_size} |"
            )
    else:
        lines.extend([
            "| Workload | Parity | Legacy Med (ms) | Legacy p95 (ms) | Pure Med (ms) | Pure p95 (ms) | Speedup (leg/pure) | Legacy Size (B) | Pure Size (B) |",
            "|---|---:|---:|---:|---:|---:|---:|---:|---:|",
        ])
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

    lines.extend([
        "",
        "## Parity Verification",
        "",
        "All compiled binaries (AE Legacy, AE Pure-MIR"
        + (", and Rust `-O`" if has_rustc else "")
        + ") are verified for byte-for-byte stdout parity prior to timing and on every measured iteration.",
        "",
        "| Workload | Source | Parity | Stdout Bytes | Stdout SHA-256 |",
        "|---|---|---:|---:|---|",
    ])
    for r in report["results"]:
        parity_str = "PASS" if r["parity"] else "FAIL"
        lines.append(
            f"| {r['workload']} | `{r['source']}` | {parity_str} | "
            f"{r['stdout_bytes']} | `{r['stdout_sha256']}` |"
        )

    lines.append("")
    return "\n".join(lines)


def print_summary_table(report: dict) -> None:
    """Print a compact summary table to stdout."""
    env = report["environment"]
    has_rustc = any("rustc" in r for r in report["results"])
    print(f"ae version: {env['ae_version']}")
    if env.get("rustc_version"):
        print(f"rustc:      {env['rustc_version']}")
    print(f"platform:   {env['platform']} ({env['machine']})")
    print(f"python:     {env['python_version']}")
    print(f"iterations: {report['iterations']} (warmup={report['warmup']})")
    print()

    if has_rustc:
        header = (
            f"{'Workload':<14} {'Parity':<7} {'LegMed(ms)':>10} {'LegP95(ms)':>10} "
            f"{'PureMed(ms)':>11} {'PureP95(ms)':>11} {'Leg/Pure':>9} "
            f"{'RustMed(ms)':>11} {'RustP95(ms)':>11} {'Pure/Rust':>9} "
            f"{'LegSize':>9} {'PureSize':>9} {'RustSize':>9}"
        )
        print(header)
        print("-" * len(header))
        for r in report["results"]:
            leg = r["legacy"]
            pur = r["pure"]
            parity = "PASS" if r["parity"] else "FAIL"
            if "rustc" in r:
                rst = r["rustc"]
                rust_med_s = f"{rst['median_ms']:>11.2f}"
                rust_p95_s = f"{rst['p95_ms']:>11.2f}"
                ratio_s = f"{r['ratio_pure_over_rustc']:>8.3f}x"
                rust_sz_s = f"{rst['binary_bytes']:>9}"
            else:
                rust_med_s = f"{'N/A':>11}"
                rust_p95_s = f"{'N/A':>11}"
                ratio_s = f"{'N/A':>9}"
                rust_sz_s = f"{'N/A':>9}"
            print(
                f"{r['workload']:<14} {parity:<7} {leg['median_ms']:>10.2f} {leg['p95_ms']:>10.2f} "
                f"{pur['median_ms']:>11.2f} {pur['p95_ms']:>11.2f} "
                f"{r['speedup_legacy_over_pure']:>8.3f}x "
                f"{rust_med_s} {rust_p95_s} {ratio_s} "
                f"{leg['binary_bytes']:>9} {pur['binary_bytes']:>9} {rust_sz_s}"
            )
    else:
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
    parser.add_argument(
        "--compare-rustc",
        action="store_true",
        help="Also compile and benchmark equivalent Rust (-O) reference programs when rustc is on PATH.",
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

    rustc_bin: str | None = None
    rustc_version: str | None = None
    if args.compare_rustc:
        rustc_bin = shutil.which("rustc")
        if rustc_bin:
            rustc_version = query_rustc_version(rustc_bin)
        else:
            print(
                "Notice: --compare-rustc requested, but 'rustc' was not found on PATH; "
                "skipping Rust baseline.",
                file=sys.stderr,
            )

    env: dict[str, str] = {
        "os": f"{platform.system()} {platform.release()}",
        "platform": platform.platform(),
        "machine": platform.machine(),
        "processor": platform.processor(),
        "python_version": platform.python_version(),
        "ae_version": query_ae_version(ae_bin),
    }
    if rustc_version:
        env["rustc_version"] = rustc_version

    report = {
        "timestamp_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "warmup": args.warmup,
        "iterations": args.iterations,
        "environment": env,
        "results": [],
    }

    with tempfile.TemporaryDirectory(prefix="ae-bench-compare-") as tmp:
        work_dir = Path(tmp)
        for src in sources:
            res = benchmark_workload(
                ae_bin,
                src,
                work_dir,
                args.warmup,
                args.iterations,
                rustc_bin=rustc_bin,
            )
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
