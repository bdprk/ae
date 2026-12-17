#!/usr/bin/env python3
"""Parity gate for the self-hosted AE typechecker (M7.2.04).

Builds `selfhost/typechecker.ae` once to a temporary binary, runs its built-in
smoke suite, and compares its function signature summaries and accept/reject
verdict against `ae check` and `ae emit-types` across a curated set of positive
and negative type-checking fixtures.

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
TYPECHECKER = ROOT / "selfhost" / "typechecker.ae"

# Curated positive and negative fixtures: (relative_path, expect_valid)
CURATED_FIXTURES = [
    ("tests/types/locals.ae", True),
    ("tests/types/calls.ae", True),
    ("tests/types/methods.ae", True),
    ("tests/types/slices.ae", True),
    ("tests/run/arithmetic.ae", True),
    ("tests/types/rejected.ae", False),
    ("tests/run/annotated_enum_inference.ae", True),
    ("tests/run/container_spelling_inference.ae", True),
    ("tests/run/empty_vec_inference.ae", True),
    ("tests/run/nested_vector_fields.ae", True),
    ("tests/run/nested_vector_index.ae", True),
    ("tests/run/prelude_result.ae", True),
    ("tests/run/string_spelling.ae", True),
    ("tests/ui/typed_binding_mismatch.ae", False),
    ("tests/ui/char_arith_rejected.ae", False),
    ("tests/ui/f32_mixed_f64.ae", False),
    ("tests/ui/i8_mixed_width_i64.ae", False),
    ("tests/ui/u8_cast_literal_oob.ae", False),
    ("tests/ui/i8_cast_literal_oob.ae", False),
    ("tests/ui/u16_cast_literal_oob.ae", False),
    ("tests/ui/i16_cast_literal_oob.ae", False),
    ("tests/ui/u64_cast_neg_literal_oob.ae", False),
    ("tests/ui/cast_contract.ae", False),
]

REF_FN_RE = re.compile(r"^fn #\d+\s+([A-Za-z_][A-Za-z0-9_]*)\s*$")
CAND_FN_RE = re.compile(r"^\s*fn\s+([A-Za-z_][A-Za-z0-9_]*)\(([^)]*)\)\s*->\s*(.+?)\s*$")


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


def parse_ref_functions(text: str) -> list[tuple[str, int, str]]:
    """Extract (fn_name, param_count, ret_ty) for top-level functions from `ae emit-types`."""
    fns: list[tuple[str, int, str]] = []
    lines = text.split("\n")
    i = 0
    while i < len(lines):
        m = REF_FN_RE.match(lines[i])
        if not m:
            i += 1
            continue
        fn_name = m.group(1)
        # Skip impl methods (e.g. `Doc::rename`)
        if "::" in fn_name:
            i += 1
            continue
        param_count = 0
        ret_ty = "void"
        i += 1
        while i < len(lines) and lines[i].startswith("  "):
            line = lines[i].strip()
            if line == "params:":
                i += 1
                while i < len(lines) and lines[i].startswith("    "):
                    param_count += 1
                    i += 1
                continue
            if line.startswith("return:"):
                raw_ret = line.split(":", 1)[1].strip()
                ret_ty = "void" if raw_ret == "(none)" else raw_ret
            i += 1
        fns.append((fn_name, param_count, ret_ty))
    return fns


def count_params(params_str: str) -> int:
    """Count top-level comma-separated parameters; generic arguments carry commas."""
    if not params_str.strip():
        return 0
    depth = 0
    count = 1
    for ch in params_str:
        if ch in "[(<":
            depth += 1
        elif ch in "])>":
            depth -= 1
        elif ch == "," and depth == 0:
            count += 1
    return count


def canonical_spelling(ty: str) -> str:
    return (ty.replace("Vec[", "vec[").replace("Map[", "map[")
            .replace("Set[", "set[").replace("Deque[", "deque["))


def parse_cand_output(text: str) -> tuple[list[tuple[str, int, str]], list[str]]:
    """Extract (fn_name, param_count, ret_ty) list and diagnostics from candidate output."""
    fns: list[tuple[str, int, str]] = []
    diags: list[str] = []
    section = ""
    for line in text.split("\n"):
        if line == "functions:":
            section = "functions"
            continue
        if line == "diagnostics:":
            section = "diagnostics"
            continue
        if section == "functions":
            if line.strip() == "none":
                continue
            m = CAND_FN_RE.match(line)
            if m:
                fn_name = m.group(1)
                params_str = m.group(2).strip()
                param_count = count_params(params_str)
                ret_ty = m.group(3).strip()
                fns.append((fn_name, param_count, ret_ty))
        elif section == "diagnostics":
            stripped = line.strip()
            if stripped and stripped != "none":
                diags.append(stripped)
    return fns, diags


def run_candidate(binary: Path | None, args: list[str]) -> subprocess.CompletedProcess[bytes]:
    if BACKEND == "interp":
        cmd = [str(AE), "run", str(TYPECHECKER), "--interp"]
        if args:
            cmd += ["--"] + args
        return subprocess.run(cmd, cwd=ROOT, capture_output=True)
    return subprocess.run([str(binary)] + args, cwd=ROOT, capture_output=True)


def main() -> int:
    with tempfile.TemporaryDirectory(prefix="ae-typechecker-") as tmp:
        binary: Path | None = None
        if BACKEND != "interp":
            binary = Path(tmp) / ("typechecker.exe" if os.name == "nt" else "typechecker")
            build_cmd = [str(AE), "build"]
            if BACKEND == "legacy":
                build_cmd.append("--legacy")
            elif BACKEND == "pure":
                build_cmd.append("--pure")
            build_cmd += [str(TYPECHECKER), "-o", str(binary)]
            built = subprocess.run(build_cmd, cwd=ROOT, capture_output=True)
            if built.returncode != 0 or not binary.exists():
                sys.stderr.write("could not build selfhost/typechecker.ae:\n")
                sys.stderr.write(built.stderr.decode("utf-8", "replace"))
                return 1

        agreed = 0
        diverged = 0

        # 1. Built-in smoke suite
        smoke = run_candidate(binary, [])
        smoke_out = norm(smoke.stdout)
        if smoke.returncode == 0 and "selfhost/typechecker.ae smoke: 2/2 passed" in smoke_out:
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
            ref_types = subprocess.run([str(AE), "emit-types", str(f)], cwd=ROOT, capture_output=True)
            cand = run_candidate(binary, [str(f)])

            ref_ok = ref_chk.returncode == 0
            cand_ok = cand.returncode == 0
            ref_fns = parse_ref_functions(norm(ref_types.stdout))
            cand_fns, cand_diags = parse_cand_output(norm(cand.stdout))
            ref_fns = [(name, count, canonical_spelling(ty)) for name, count, ty in ref_fns]
            cand_fns = [(name, count, canonical_spelling(ty)) for name, count, ty in cand_fns]

            diag_ok = (len(cand_diags) == 0) if expect_valid else (len(cand_diags) > 0)
            if ref_ok == expect_valid and cand_ok == expect_valid and diag_ok and ref_fns == cand_fns:
                agreed += 1
            else:
                diverged += 1
                print(f"DIVERGED {rel_path}")
                print(f"  expect_valid={expect_valid} ref_ok={ref_ok} cand_ok={cand_ok}")
                if ref_fns != cand_fns:
                    print(f"  fns rust={ref_fns}\n  fns ae  ={cand_fns}")
                if not diag_ok:
                    print(f"  cand_diags={cand_diags}")

        # 3. Whole `tests/run` acceptance sweep: every fixture the reference
        # accepts must also be accepted by the self-hosted checker. Signatures
        # are pinned only by the curated list above; this sweep catches a
        # checker that starts rejecting real programs.
        skip_corpus = os.environ.get("AE_PARITY_CORPUS", "1") == "0"
        sweep_total = 0
        sweep_diverged = 0
        for fixture in ([] if skip_corpus else sorted((ROOT / "tests" / "run").glob("*.ae"))):
            ref_chk = subprocess.run([str(AE), "check", str(fixture)], cwd=ROOT, capture_output=True)
            if ref_chk.returncode != 0:
                continue
            sweep_total += 1
            cand = run_candidate(binary, [str(fixture)])
            if cand.returncode != 0:
                sweep_diverged += 1
                print(f"DIVERGED corpus {fixture.relative_to(ROOT)}")
        if skip_corpus:
            print("  run corpus: skipped (AE_PARITY_CORPUS=0)")
        else:
            print(f"  run corpus: {sweep_total - sweep_diverged}/{sweep_total} accepted")
        diverged += sweep_diverged

        sweep_ex_total = 0
        sweep_ex_bad = 0
        for fixture in ([] if skip_corpus else sorted((ROOT / "examples").glob("*.ae"))):
            ref_chk = subprocess.run([str(AE), "check", str(fixture)], cwd=ROOT, capture_output=True)
            if ref_chk.returncode != 0:
                continue
            sweep_ex_total += 1
            cand = run_candidate(binary, [str(fixture)])
            if cand.returncode != 0:
                sweep_ex_bad += 1
                print(f"DIVERGED example {fixture.relative_to(ROOT)}")
        if skip_corpus:
            print("  examples: skipped (AE_PARITY_CORPUS=0)")
        else:
            print(f"  examples: {sweep_ex_total - sweep_ex_bad}/{sweep_ex_total} accepted")
        if not skip_corpus and (sweep_ex_total == 0 or sweep_ex_bad != 0):
            diverged += 1

        print(f"typechecker parity [{BACKEND}]: {agreed} agreed, {diverged} diverged")
        return 1 if diverged else 0


if __name__ == "__main__":
    sys.exit(main())
