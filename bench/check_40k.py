"""Measure incremental ae check on 40,000 lines in 100 modules."""

import argparse
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile
import time

SCENARIOS = {
    "cold": ("miss", 0, "unavailable"),
    "warm": ("hit", 100, "stable"),
    "private_edit": ("miss", 99, "stable"),
    "public_edit": ("miss", 99, "changed"),
}


def module(index, delta=1, expose=False):
    lines = []
    for n in range(40):
        visibility = "pub " if n < 3 or (n == 3 and expose) else ""
        lines.append(f"{visibility}fn step_{index}_{n}(x: i64) -> i64 {{")
        lines.append(f"    var y = x + {delta if n == 3 else 1};")
        lines.extend(f"    y += {i};" for i in range(1, 7))
        lines.extend(["    return y;", "}"])
    return "\n".join(lines) + "\n"


def generate(root):
    lines = []
    for i in range(99):
        (root / f"part{i}.ae").write_text(module(i), encoding="utf-8")
        lines.append(f'use "part{i}.ae";')
    lines.extend(["fn main() {", "    var x = 0;"])
    lines.extend(f"    x = step_{i}_{n}(x);" for i in range(99) for n in range(3))
    lines.extend(["    print(x);", "}"])
    (root / "main.ae").write_text("\n".join(lines) + "\n", encoding="utf-8")
    files = list(root.glob("*.ae"))
    if len(files) != 100 or sum(p.read_bytes().count(b"\n") for p in files) != 40_000:
        raise RuntimeError("unexpected corpus size")


def measure(ae, root, scenario):
    env = dict(os.environ, AE_CACHE=str(root / "cache"), AE_TIMINGS="1")
    env.pop("AE_CACHE_LIMIT", None)
    start = time.perf_counter()
    run = subprocess.run([ae, "check", "main.ae"], cwd=root, env=env,
                         capture_output=True, text=True, encoding="utf-8", errors="replace")
    elapsed = (time.perf_counter() - start) * 1000
    status = re.search(r"check-cache: (\w+) interfaces_reused=(\d+) interfaces=(\w+)", run.stderr)
    timing = re.search(r"frontend_ms=([\d.]+)", run.stderr)
    if run.returncode or not status or not timing:
        raise RuntimeError(f"{scenario} failed: {run.stderr}")
    observed = (status[1], int(status[2]), status[3])
    if observed != SCENARIOS[scenario]:
        raise RuntimeError(f"{scenario}: expected {SCENARIOS[scenario]}, got {observed}")
    return {"wall_ms": round(elapsed, 3), "frontend_ms": float(timing[1])}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ae", type=Path, required=True)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--json", type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--max-regression-pct", type=float)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    if (args.baseline is None) != (args.max_regression_pct is None):
        parser.error("supply both --baseline and --max-regression-pct")
    ae = args.ae.resolve(strict=True)
    samples = {name: [] for name in SCENARIOS}
    for _ in range(args.runs):
        with tempfile.TemporaryDirectory(prefix="ae-check-40k-") as directory:
            root = Path(directory)
            generate(root)
            for name in SCENARIOS:
                if name in ("private_edit", "public_edit"):
                    (root / "part42.ae").write_text(
                        module(42, delta=2, expose=name == "public_edit"), encoding="utf-8")
                samples[name].append(measure(ae, root, name))
    medians = {name: statistics.median(s["frontend_ms"] for s in rows)
               for name, rows in samples.items()}
    report = {"lines": 40000, "modules": 100, "samples": samples, "median_frontend_ms": medians}
    baseline = json.loads(args.baseline.read_text(encoding="utf-8")) if args.baseline else None
    rendered = json.dumps(report, indent=2)
    print(rendered)
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(rendered + "\n", encoding="utf-8")
    if baseline is not None:
        limit = 1 + args.max_regression_pct / 100
        failed = [k for k, ms in medians.items() if ms > baseline["median_frontend_ms"][k] * limit]
        if failed:
            raise SystemExit("frontend regression: " + ", ".join(failed))


if __name__ == "__main__":
    main()
