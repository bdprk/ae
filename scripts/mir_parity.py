#!/usr/bin/env python3
"""Parity gate for the self-hosted AE MIR + borrow-checker stage (M7.2.05).

Builds `selfhost/mir.ae` once to a temporary binary, runs its built-in smoke
suite, and compares its MIR lowering + move/borrow accept/reject verdict against
`ae check` across a curated set of positive and negative ownership/move/borrow
fixtures from `tests/run/*.ae` and `tests/ui/*.ae`.

Exit code 0 when every check agrees; 1 otherwise.
"""
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BACKEND = sys.argv[1] if len(sys.argv) > 1 else "legacy"
MIR_STAGE = ROOT / "selfhost" / "mir.ae"

# Curated positive and negative ownership/move/borrow fixtures: (relative_path, expect_valid)
CURATED_FIXTURES = [
    ("tests/run/arithmetic.ae", True),
    ("tests/run/borrow_move_after_last_use.ae", True),
    ("tests/run/borrow_write_after_last_use.ae", True),
    ("tests/run/borrow_views.ae", True),
    ("tests/run/borrow_mut_call_after_cursor.ae", True),
    ("tests/run/struct_borrow.ae", True),
    ("tests/run/struct_mut_borrow.ae", True),
    ("tests/ui/use_after_move.ae", False),
    ("tests/ui/borrow_move_during_view.ae", False),
    ("tests/ui/borrow_write_during_view.ae", False),
    ("tests/ui/borrow_mut_call_during_view.ae", False),
    ("tests/ui/borrow_mut_arg_during_view.ae", False),
    ("tests/ui/mut_borrow_shared.ae", False),
    ("tests/ui/mut_borrow_immutable.ae", False),
    ("tests/ui/struct_borrow_moved.ae", False),
]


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


def run_candidate(binary: Path | None, args: list[str]) -> subprocess.CompletedProcess[bytes]:
    if BACKEND == "interp":
        cmd = [str(AE), "run", str(MIR_STAGE), "--interp"]
        if args:
            cmd += ["--"] + args
        return subprocess.run(cmd, cwd=ROOT, capture_output=True)
    return subprocess.run([str(binary)] + args, cwd=ROOT, capture_output=True)


def parse_diagnostics(text: str) -> list[str]:
    diags: list[str] = []
    in_diag = False
    for line in text.split("\n"):
        if line == "diagnostics:":
            in_diag = True
            continue
        if in_diag:
            s = line.strip()
            if s and s != "none":
                diags.append(s)
    return diags


def main() -> int:
    with tempfile.TemporaryDirectory(prefix="ae-mir-") as tmp:
        binary: Path | None = None
        if BACKEND != "interp":
            binary = Path(tmp) / ("mir.exe" if os.name == "nt" else "mir")
            build_cmd = [str(AE), "build"]
            if BACKEND == "legacy":
                build_cmd.append("--legacy")
            elif BACKEND == "pure":
                build_cmd.append("--pure")
            build_cmd += [str(MIR_STAGE), "-o", str(binary)]
            built = subprocess.run(build_cmd, cwd=ROOT, capture_output=True)
            if built.returncode != 0 or not binary.exists():
                sys.stderr.write("could not build selfhost/mir.ae:\n")
                sys.stderr.write(built.stderr.decode("utf-8", "replace"))
                return 1

        agreed = 0
        diverged = 0

        # 1. Built-in smoke suite
        smoke = run_candidate(binary, [])
        smoke_out = norm(smoke.stdout)
        if smoke.returncode == 0 and "selfhost/mir.ae smoke: 2/2 passed" in smoke_out:
            agreed += 1
        else:
            diverged += 1
            print("DIVERGED built-in smoke suite")
            print(f"  exit={smoke.returncode}\n  stdout={smoke_out}")

        # 2. Curated positive & negative fixtures
        for rel_path, expect_valid in CURATED_FIXTURES:
            f = ROOT / rel_path
            if not f.exists():
                diverged += 1
                print(f"DIVERGED missing fixture {rel_path}")
                continue

            ref_chk = subprocess.run([str(AE), "check", str(f)], cwd=ROOT, capture_output=True)
            cand_chk = run_candidate(binary, [str(f)])
            cand_dump = run_candidate(binary, ["--dump", str(f)])

            ref_ok = ref_chk.returncode == 0
            cand_ok = cand_chk.returncode == 0
            dump_out = norm(cand_dump.stdout)
            has_bb = "  bb0:" in dump_out and "    return" in dump_out
            diags = parse_diagnostics(dump_out)
            diag_ok = (len(diags) == 0) if expect_valid else (len(diags) > 0)

            if ref_ok == expect_valid and cand_ok == expect_valid and has_bb and diag_ok:
                agreed += 1
            else:
                diverged += 1
                print(f"DIVERGED {rel_path}")
                print(f"  expect_valid={expect_valid} ref_ok={ref_ok} cand_ok={cand_ok} has_bb={has_bb}")
                if not diag_ok:
                    print(f"  diags={diags}")
                if not has_bb:
                    print(f"  dump_out={dump_out[:400]}")

        # 3. Whole `tests/run` acceptance sweep at a 97% floor. The stage is a
        # move/borrow checker over the same language the Rust checker accepts;
        # this ratchet records the corpus it already covers and makes a
        # regression visible before it grows into a larger gap.
        skip_corpus = os.environ.get("AE_PARITY_CORPUS", "1") == "0"
        sweep_total = 0
        sweep_ok = 0
        for fixture in ([] if skip_corpus else sorted((ROOT / "tests" / "run").glob("*.ae"))):
            ref_chk = subprocess.run([str(AE), "check", str(fixture)], cwd=ROOT, capture_output=True)
            if ref_chk.returncode != 0:
                continue
            sweep_total += 1
            cand_chk = run_candidate(binary, [str(fixture)])
            if cand_chk.returncode == 0:
                sweep_ok += 1
            else:
                print(f"DIVERGED corpus {fixture.relative_to(ROOT)}")
        if skip_corpus:
            print("  run corpus: skipped (AE_PARITY_CORPUS=0)")
        else:
            print(f"  run corpus: {sweep_ok}/{sweep_total} accepted")
        if not skip_corpus and (sweep_total == 0 or sweep_ok * 100 < sweep_total * 97):
            diverged += 1

        sweep_ex_total = 0
        sweep_ex_ok = 0
        for fixture in ([] if skip_corpus else sorted((ROOT / "examples").glob("*.ae"))):
            ref_chk = subprocess.run([str(AE), "check", str(fixture)], cwd=ROOT, capture_output=True)
            if ref_chk.returncode != 0:
                continue
            sweep_ex_total += 1
            cand_chk = run_candidate(binary, [str(fixture)])
            if cand_chk.returncode == 0:
                sweep_ex_ok += 1
            else:
                print(f"DIVERGED example {fixture.relative_to(ROOT)}")
        if skip_corpus:
            print("  examples: skipped (AE_PARITY_CORPUS=0)")
        else:
            print(f"  examples: {sweep_ex_ok}/{sweep_ex_total} accepted")
        if not skip_corpus and (sweep_ex_total == 0 or sweep_ex_ok != sweep_ex_total):
            diverged += 1

        print(f"mir parity [{BACKEND}]: {agreed} agreed, {diverged} diverged")
        return 1 if diverged else 0


if __name__ == "__main__":
    sys.exit(main())
