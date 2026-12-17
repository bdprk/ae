#!/usr/bin/env python3
"""Parity gate for the self-hosted AE resolver (M7.2.03).

Builds `selfhost/resolver.ae` once to a temporary binary, runs its built-in
smoke suite, and compares its top-level symbol table and name-resolution
diagnostics against `ae emit-resolve` over `tests/resolve/*.ae`.

Exit code 0 when every check agrees; 1 otherwise.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BACKEND = sys.argv[1] if len(sys.argv) > 1 else "legacy"
RESOLVER = ROOT / "selfhost" / "resolver.ae"

ITEM_RE = re.compile(r"^#\d+\s+(function|struct|enum|trait)\s+([A-Za-z_][A-Za-z0-9_]*)\b")
AE_ITEM_RE = re.compile(r"^\s*#\d+\s+(function|struct|enum|trait)\s+([A-Za-z_][A-Za-z0-9_]*)\b")
REF_DIAG_RE = re.compile(
    r"^.+?:(\d+:\d+):\s+(duplicate top-level name|duplicate variable|unknown variable)\s+'([^']+)'"
)
CAND_DIAG_RE = re.compile(
    r"^\s*(\d+:\d+):\s+(duplicate top-level name|duplicate local|unknown identifier)\s+'([^']+)'"
)


def find_executable() -> Path:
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
    return Path(target_directory) / "debug" / name


AE = find_executable()


def norm(b: bytes) -> str:
    return b.decode("utf-8", "replace").replace("\r\n", "\n").rstrip("\n")


def parse_ref_output(text: str) -> tuple[list[tuple[str, str]], list[tuple[str, str, str]]]:
    items: list[tuple[str, str]] = []
    diags: list[tuple[str, str, str]] = []
    section = ""
    for line in text.split("\n"):
        if line == "items:":
            section = "items"
            continue
        if line == "diagnostics:":
            section = "diagnostics"
            continue
        if line.startswith(("types:", "locals in ", "occurrences in ", "use headers:")):
            section = ""
            continue
        if section == "items":
            m = ITEM_RE.match(line.strip())
            if m:
                items.append((m.group(1), m.group(2)))
        elif section == "diagnostics":
            m = REF_DIAG_RE.match(line.strip())
            if m:
                kind = m.group(2).replace("variable", "local").replace("unknown local", "unknown")
                if m.group(2) == "duplicate top-level name":
                    kind = "dup-top"
                elif m.group(2) == "duplicate variable":
                    kind = "dup-local"
                else:
                    kind = "unknown"
                diags.append((m.group(1), kind, m.group(3)))
    return items, diags


def parse_cand_output(text: str) -> tuple[list[tuple[str, str]], list[tuple[str, str, str]]]:
    items: list[tuple[str, str]] = []
    diags: list[tuple[str, str, str]] = []
    section = ""
    for line in text.split("\n"):
        if line == "items:":
            section = "items"
            continue
        if line == "diagnostics:":
            section = "diagnostics"
            continue
        if line.startswith("locals in "):
            section = ""
            continue
        if section == "items":
            m = AE_ITEM_RE.match(line)
            if m:
                items.append((m.group(1), m.group(2)))
        elif section == "diagnostics":
            m = CAND_DIAG_RE.match(line)
            if m:
                if m.group(2) == "duplicate top-level name":
                    kind = "dup-top"
                elif m.group(2) == "duplicate local":
                    kind = "dup-local"
                else:
                    kind = "unknown"
                diags.append((m.group(1), kind, m.group(3)))
    return items, diags


def run_candidate(binary: Path | None, args: list[str]) -> subprocess.CompletedProcess[bytes]:
    if BACKEND == "interp":
        cmd = [str(AE), "run", str(RESOLVER), "--interp"]
        if args:
            cmd += ["--"] + args
        return subprocess.run(cmd, cwd=ROOT, capture_output=True)
    return subprocess.run([str(binary)] + args, cwd=ROOT, capture_output=True)


def main() -> int:
    fixtures = sorted((ROOT / "tests" / "resolve").glob("*.ae"))
    if not fixtures:
        sys.stderr.write("no fixtures found under tests/resolve/*.ae\n")
        return 1

    with tempfile.TemporaryDirectory(prefix="ae-resolver-") as tmp:
        binary: Path | None = None
        if BACKEND != "interp":
            binary = Path(tmp) / ("resolver.exe" if os.name == "nt" else "resolver")
            build_cmd = [str(AE), "build"]
            if BACKEND == "legacy":
                build_cmd.append("--legacy")
            elif BACKEND == "pure":
                build_cmd.append("--pure")
            build_cmd += [str(RESOLVER), "-o", str(binary)]
            built = subprocess.run(build_cmd, cwd=ROOT, capture_output=True)
            if built.returncode != 0 or not binary.exists():
                sys.stderr.write("could not build selfhost/resolver.ae:\n")
                sys.stderr.write(built.stderr.decode("utf-8", "replace"))
                return 1

        agreed = 0
        diverged = 0

        # 1. Built-in smoke suite
        smoke = run_candidate(binary, [])
        smoke_out = norm(smoke.stdout)
        if smoke.returncode == 0 and "selfhost/resolver.ae smoke: 2/2 passed" in smoke_out:
            agreed += 1
        else:
            diverged += 1
            print("DIVERGED built-in smoke suite")
            print(f"  exit={smoke.returncode}\n  stdout={smoke_out}")

        # 2. Curated tests/resolve/*.ae fixtures
        for f in fixtures:
            ref = subprocess.run([str(AE), "emit-resolve", str(f)], cwd=ROOT, capture_output=True)
            cand = run_candidate(binary, [str(f)])
            ref_items, ref_diags = parse_ref_output(norm(ref.stdout))
            cand_items, cand_diags = parse_cand_output(norm(cand.stdout))

            if cand.returncode == 0 and ref_items == cand_items and ref_diags == cand_diags:
                agreed += 1
            else:
                diverged += 1
                print(f"DIVERGED {f.relative_to(ROOT)}")
                if cand.returncode != 0:
                    print(f"  exit={cand.returncode} stderr={norm(cand.stderr)}")
                if ref_items != cand_items:
                    print(f"  items rust={ref_items}\n  items ae  ={cand_items}")
                if ref_diags != cand_diags:
                    print(f"  diags rust={ref_diags}\n  diags ae  ={cand_diags}")

        # 3. Whole `tests/run` name-resolution sweep: every program the
        # reference accepts must resolve without a false unknown/duplicate
        # diagnostic. Imports are loaded before the local pass, so standard
        # library calls do not appear as unknown identifiers.
        skip_corpus = os.environ.get("AE_PARITY_CORPUS", "1") == "0"
        sweep_total = 0
        sweep_bad = 0
        for f in ([] if skip_corpus else sorted((ROOT / "tests" / "run").glob("*.ae"))):
            ref = subprocess.run([str(AE), "check", str(f)], cwd=ROOT, capture_output=True)
            if ref.returncode != 0:
                continue
            sweep_total += 1
            cand = run_candidate(binary, [str(f)])
            _, cand_diags = parse_cand_output(norm(cand.stdout))
            if cand.returncode != 0 or cand_diags:
                sweep_bad += 1
                print(f"DIVERGED corpus {f.relative_to(ROOT)}: {cand_diags[:3]}")
        if skip_corpus:
            print("  run corpus: skipped (AE_PARITY_CORPUS=0)")
        else:
            print(f"  run corpus: {sweep_total - sweep_bad}/{sweep_total} clean")
        if not skip_corpus and (sweep_total == 0 or sweep_bad != 0):
            diverged += 1

        sweep_ex_total = 0
        sweep_ex_bad = 0
        for f in ([] if skip_corpus else sorted((ROOT / "examples").glob("*.ae"))):
            ref = subprocess.run([str(AE), "check", str(f)], cwd=ROOT, capture_output=True)
            if ref.returncode != 0:
                continue
            sweep_ex_total += 1
            cand = run_candidate(binary, [str(f)])
            _, cand_diags = parse_cand_output(norm(cand.stdout))
            if cand.returncode != 0 or cand_diags:
                sweep_ex_bad += 1
                print(f"DIVERGED example {f.relative_to(ROOT)}: {cand_diags[:3]}")
        if skip_corpus:
            print("  examples: skipped (AE_PARITY_CORPUS=0)")
        else:
            print(f"  examples: {sweep_ex_total - sweep_ex_bad}/{sweep_ex_total} clean")
        if not skip_corpus and (sweep_ex_total == 0 or sweep_ex_bad != 0):
            diverged += 1

        print(f"resolver parity [{BACKEND}]: {agreed} agreed, {diverged} diverged")
        return 1 if diverged else 0


if __name__ == "__main__":
    sys.exit(main())
