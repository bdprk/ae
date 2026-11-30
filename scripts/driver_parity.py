#!/usr/bin/env python3
"""Differential gate for the self-hosted AE codegen driver (M7.2.06).

Compiles `selfhost/driver.ae` once (on `legacy` or `pure`, or runs it under
`--interp`), then builds and runs `examples/hello.ae` and core `examples/*.ae`
and `tests/run/*.ae` fixtures using both `ae run` and `selfhost/driver.ae`.
Asserts byte-identical stdout and matching exit codes.

Exit code 0 when every compared program agrees; 1 otherwise.
"""
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BACKEND = sys.argv[1] if len(sys.argv) > 1 else "legacy"
DRIVER = ROOT / "selfhost" / "driver.ae"

# Core executable subset fixtures (functions, locals, arithmetic, control flow,
# strings, structs, impl methods, enums/match, vectors, arrays, pointers, prints,
# asserts, returns).
FIXTURES = [
    "examples/hello.ae",
    "examples/arithmetic.ae",
    "examples/arrays.ae",
    "examples/borrow.ae",
    "examples/concat.ae",
    "examples/control-flow.ae",
    "examples/enums.ae",
    "examples/field_view.ae",
    "examples/float_stats.ae",
    "examples/functions.ae",
    "examples/heart.ae",
    "examples/loops.ae",
    "examples/math_basics.ae",
    "examples/methods.ae",
    "examples/strings.ae",
    "examples/struct_borrow.ae",
    "examples/struct_mut_borrow.ae",
    "examples/vectors.ae",
    "tests/run/arithmetic.ae",
    "tests/run/array_copy.ae",
    "tests/run/array_for.ae",
    "tests/run/borrow_move_after_last_use.ae",
    "tests/run/borrow_mut_arg_after_last_use.ae",
    "tests/run/borrow_mut_call_after_last_use.ae",
    "tests/run/borrow_mut_call_read_before.ae",
    "tests/run/borrow_write_after_last_use.ae",
    "tests/run/bytes_values.ae",
    "tests/run/cfg_loops.ae",
    "tests/run/compound_call_string.ae",
    "tests/run/divide_by_zero.ae",
    "tests/run/f32_char_unit_ptr_usize.ae",
    "tests/run/field_receiver_indexing.ae",
    "tests/run/field_str_element.ae",
    "tests/run/i8_u8_primitives.ae",
    "tests/run/indexed_borrow_arguments.ae",
    "tests/run/int_widths_primitives.ae",
    "tests/run/methods.ae",
    "tests/run/mut_param_fields.ae",
    "tests/run/nested_field_stores.ae",
    "tests/run/owned_string_fields.ae",
    "tests/run/owned_struct_return.ae",
    "tests/run/place_borrow_arguments.ae",
    "tests/run/self_type.ae",
    "tests/run/string_vector_literals.ae",
    "tests/run/struct_borrow.ae",
    "tests/run/struct_mut_borrow.ae",
    "tests/run/struct_value_params.ae",
    "tests/run/text_builder.ae",
    "tests/run/text_builder_forin.ae",
    "tests/run/text_builder_join.ae",
    "tests/run/typed_bindings.ae",
    "tests/run/unsafe_block.ae",
    "tests/run/unsafe_fn_call.ae",
    "tests/run/unsafe_pointer_deref.ae",
    "tests/run/unsafe_pointer_write.ae",
    "tests/run/vec_owned_struct.ae",
    "tests/run/vector_element_field_reads.ae",
    "tests/run/vector_out_of_bounds.ae",
]

RUN_MODE_FIXTURES = [
    "examples/hello.ae",
    "examples/arithmetic.ae",
    "examples/control-flow.ae",
    "examples/functions.ae",
    "examples/loops.ae",
    "examples/strings.ae",
    "examples/methods.ae",
    "tests/run/struct_mut_borrow.ae",
]


def find_executable() -> Path:
    name = "ae.exe" if os.name == "nt" else "ae"
    legacy = ROOT / "target" / "debug" / name
    if legacy.exists():
        return legacy
    metadata = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        capture_output=True, check=True, cwd=ROOT,
    )
    import json
    target_directory = json.loads(metadata.stdout)["target_directory"]
    return Path(target_directory) / "debug" / name


AE = find_executable()


def norm(b: bytes) -> bytes:
    return b.replace(b"\r\n", b"\n")


def main() -> int:
    exe_suffix = ".exe" if os.name == "nt" else ""
    with tempfile.TemporaryDirectory(prefix="ae-driver-") as tmp:
        tmp_dir = Path(tmp)
        driver_bin = tmp_dir / f"driver{exe_suffix}"
        if BACKEND != "interp":
            build_cmd = [str(AE), "build"]
            if BACKEND == "pure":
                build_cmd.append("--pure")
            build_cmd += [str(DRIVER), "-o", str(driver_bin)]
            built = subprocess.run(build_cmd, cwd=ROOT, capture_output=True)
            if built.returncode != 0 or not driver_bin.exists():
                sys.stderr.write("could not build selfhost/driver.ae:\n")
                sys.stderr.write(built.stderr.decode("utf-8", "replace"))
                return 1

        agreed = diverged = 0
        targets = RUN_MODE_FIXTURES if BACKEND == "interp" else FIXTURES
        for idx, rel in enumerate(targets):
            fixture = ROOT / rel
            ref = subprocess.run([str(AE), "run", str(fixture)], cwd=ROOT, capture_output=True)

            out_bin = tmp_dir / f"prog_{idx}{exe_suffix}"
            if BACKEND == "interp":
                bld = subprocess.run(
                    [str(AE), "run", str(DRIVER), "--interp", "--", "build", str(fixture), "-o", str(out_bin)],
                    cwd=ROOT, capture_output=True,
                )
            else:
                bld = subprocess.run(
                    [str(driver_bin), "build", str(fixture), "-o", str(out_bin)],
                    cwd=ROOT, capture_output=True,
                )
            if bld.returncode != 0 or not out_bin.exists():
                diverged += 1
                print(f"DIVERGED {rel}: selfhost/driver.ae failed to build (rc={bld.returncode})")
                print("  stdout:", bld.stdout.decode("utf-8", "replace")[:300])
                print("  stderr:", bld.stderr.decode("utf-8", "replace")[:300])
                continue

            cand = subprocess.run([str(out_bin)], cwd=ROOT, capture_output=True)
            if norm(ref.stdout) == norm(cand.stdout) and ref.returncode == cand.returncode:
                agreed += 1
            else:
                diverged += 1
                print(f"DIVERGED {rel} [build+exec]:")
                print(f"  rust rc={ref.returncode} stdout={ref.stdout!r}")
                print(f"  ae   rc={cand.returncode} stdout={cand.stdout!r}")

        if BACKEND != "interp":
            for rel in RUN_MODE_FIXTURES:
                fixture = ROOT / rel
                ref = subprocess.run([str(AE), "run", str(fixture)], cwd=ROOT, capture_output=True)
                cand = subprocess.run([str(driver_bin), "run", str(fixture)], cwd=ROOT, capture_output=True)
                if norm(ref.stdout) == norm(cand.stdout) and ref.returncode == cand.returncode:
                    agreed += 1
                else:
                    diverged += 1
                    print(f"DIVERGED {rel} [driver run]:")
                    print(f"  rust rc={ref.returncode} stdout={ref.stdout!r}")
                    print(f"  ae   rc={cand.returncode} stdout={cand.stdout!r}")

        print(f"driver parity [{BACKEND}]: {agreed} agreed, {diverged} diverged")
        return 1 if diverged else 0


if __name__ == "__main__":
    sys.exit(main())
