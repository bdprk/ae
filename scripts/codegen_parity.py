#!/usr/bin/env python3
"""End-to-end parity gate for the self-hosted AE C11 codegen stage (M7.2.06).

Builds `selfhost/codegen.ae` once to a temporary binary, runs its built-in
smoke suite, compiles a curated suite of real AE programs to C11 via
`selfhost/codegen.ae`, compiles the emitted C11 with `AE_CC` (default `gcc
-std=c11`), executes the resulting native binary, and asserts byte-for-byte
identical stdout and exit code against running the same `.ae` programs with
the Rust seed `ae` compiler.

Exit code 0 when every case agrees; 1 otherwise.
"""
import json
import os
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BACKEND = sys.argv[1] if len(sys.argv) > 1 else "legacy"
CODEGEN_STAGE = ROOT / "selfhost" / "codegen.ae"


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


def cc_command() -> list[str]:
    raw = os.environ.get("AE_CC", "").strip()
    parts = shlex.split(raw) if raw else ["gcc"]
    if not any(p.startswith("-std=") for p in parts):
        parts.append("-std=c11")
    return parts


# Curated suite of real AE programs covering the supported C11 codegen subset:
# (case_name, ae_source)
CURATED_PROGRAMS: list[tuple[str, str]] = [
    (
        "arithmetic",
        """fn main() {
    let a = 17;
    let b = 5;
    print(a + b * 2);
    print((a + b) * 2);
    print(a - b);
    print(a / b);
    print(a % b);
    print(-a + 3);
    var x = 10;
    x += 5;
    x -= 3;
    x *= 4;
    x /= 6;
    x %= 5;
    print(x);
}
""",
    ),
    (
        "conditionals",
        """fn classify(n: i64) -> i64 {
    if n < 0 {
        return -1;
    } else if n == 0 {
        return 0;
    } else if n < 10 {
        return 1;
    } else {
        return 2;
    }
}

fn main() {
    print(classify(-42));
    print(classify(0));
    print(classify(7));
    print(classify(99));
}
""",
    ),
    (
        "while_loops",
        """fn main() {
    var i = 0;
    var sum = 0;
    while i < 20 {
        i += 1;
        if i % 2 == 0 {
            continue;
        }
        if i > 13 {
            break;
        }
        sum += i;
    }
    print(i);
    print(sum);
}
""",
    ),
    (
        "recursion_fibonacci",
        """fn fib(n: i64) -> i64 {
    if n <= 1 {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}

fn main() {
    var k = 0;
    while k <= 10 {
        print(fib(k));
        k += 1;
    }
}
""",
    ),
    (
        "booleans_and_comparisons",
        """fn side_effect(flag: bool) -> bool {
    print(flag);
    return flag;
}

fn main() {
    let a = 3;
    let b = 7;
    print(a == 3);
    print(a != b);
    print(a < b);
    print(a <= 3);
    print(b > a);
    print(b >= 7);
    print(!false);
    print(!(a == b));
    print(false && side_effect(true));
    print(true || side_effect(false));
    print(true && side_effect(true));
    print(false || side_effect(false));
}
""",
    ),
    (
        "strings_and_print",
        """fn greet(prefix: &string, name: &string) -> string {
    return prefix + ", " + name + "!";
}

fn main() {
    let s1 = "hello";
    let s2 = "world";
    let joined = greet(s1, s2);
    print(joined);
    print(len(joined));
    print(s1 == "hello");
    print(s1 != s2);
    print("line1\\nline2");
}
""",
    ),
    (
        "multi_function_forward_calls",
        """fn main() {
    print(is_even(10));
    print(is_even(7));
    log_pair(3, 4);
    assert(add3(1, 2, 3) == 6);
}

fn is_even(n: i64) -> bool {
    if n == 0 { return true; }
    return is_odd(n - 1);
}

fn is_odd(n: i64) -> bool {
    if n == 0 { return false; }
    return is_even(n - 1);
}

fn add3(a: i64, b: i64, c: i64) -> i64 {
    return a + b + c;
}

fn log_pair(x: i64, y: i64) {
    print(x * 100 + y);
}
""",
    ),
    (
        "exit_code",
        """fn main() {
    print("before exit");
    exit(7);
}
""",
    ),
]


def norm_bytes(b: bytes) -> bytes:
    return b.replace(b"\r\n", b"\n")


def run_candidate(binary: Path | None, args: list[str]) -> subprocess.CompletedProcess[bytes]:
    if BACKEND == "interp":
        cmd = [str(AE), "run", str(CODEGEN_STAGE), "--interp"]
        if args:
            cmd += ["--"] + args
        return subprocess.run(cmd, cwd=ROOT, capture_output=True)
    return subprocess.run([str(binary)] + args, cwd=ROOT, capture_output=True)


def main() -> int:
    cc = cc_command()
    with tempfile.TemporaryDirectory(prefix="ae-codegen-") as tmp:
        tmp_dir = Path(tmp)
        binary: Path | None = None
        if BACKEND != "interp":
            binary = tmp_dir / ("codegen.exe" if os.name == "nt" else "codegen")
            build_cmd = [str(AE), "build"]
            if BACKEND == "legacy":
                build_cmd.append("--legacy")
            elif BACKEND == "pure":
                build_cmd.append("--pure")
            build_cmd += [str(CODEGEN_STAGE), "-o", str(binary)]
            built = subprocess.run(build_cmd, cwd=ROOT, capture_output=True)
            if built.returncode != 0 or not binary.exists():
                sys.stderr.write("could not build selfhost/codegen.ae:\n")
                sys.stderr.write(built.stderr.decode("utf-8", "replace"))
                return 1

        agreed = 0
        diverged = 0

        # 1. Built-in smoke suite
        smoke = run_candidate(binary, [])
        smoke_out = norm_bytes(smoke.stdout).decode("utf-8", "replace")
        if smoke.returncode == 0 and "selfhost/codegen.ae smoke: 2/2 passed" in smoke_out:
            agreed += 1
        else:
            diverged += 1
            print("DIVERGED built-in smoke suite")
            print(f"  exit={smoke.returncode}\n  stdout={smoke_out}")

        # 2. End-to-end compile + native run parity against Rust seed `ae`
        for name, src in CURATED_PROGRAMS:
            ae_file = tmp_dir / f"{name}.ae"
            c_file = tmp_dir / f"{name}.c"
            exe_file = tmp_dir / (f"{name}.exe" if os.name == "nt" else name)
            ae_file.write_text(src, encoding="utf-8")

            # Reference: Rust seed `ae run`
            ref_bin = tmp_dir / (f"{name}_ref.exe" if os.name == "nt" else f"{name}_ref")
            ref_build_cmd = [str(AE), "build"]
            if BACKEND == "legacy":
                ref_build_cmd.append("--legacy")
            elif BACKEND == "pure":
                ref_build_cmd.append("--pure")
            ref_build_cmd += [str(ae_file), "-o", str(ref_bin)]
            ref_built = subprocess.run(ref_build_cmd, cwd=ROOT, capture_output=True)
            if ref_built.returncode != 0:
                diverged += 1
                print(f"DIVERGED {name}: reference ae build failed")
                print(ref_built.stderr.decode("utf-8", "replace"))
                continue
            ref_run = subprocess.run([str(ref_bin)], cwd=ROOT, capture_output=True)

            # Candidate: selfhost/codegen.ae -> C11 -> native binary -> run
            emit = run_candidate(binary, [str(ae_file)])
            if emit.returncode != 0:
                diverged += 1
                print(f"DIVERGED {name}: selfhost/codegen.ae failed (exit={emit.returncode})")
                print(emit.stderr.decode("utf-8", "replace"))
                continue
            c_file.write_bytes(norm_bytes(emit.stdout))

            cc_res = subprocess.run(
                cc + [str(c_file), "-o", str(exe_file)],
                cwd=ROOT,
                capture_output=True,
            )
            if cc_res.returncode != 0 or not exe_file.exists():
                diverged += 1
                print(f"DIVERGED {name}: C compiler failed")
                print(cc_res.stderr.decode("utf-8", "replace"))
                continue

            cand_run = subprocess.run([str(exe_file)], cwd=ROOT, capture_output=True)

            want_out = norm_bytes(ref_run.stdout)
            got_out = norm_bytes(cand_run.stdout)
            if want_out == got_out and ref_run.returncode == cand_run.returncode:
                agreed += 1
            else:
                diverged += 1
                print(f"DIVERGED {name}")
                print(f"  ref  exit={ref_run.returncode} stdout={want_out!r}")
                print(f"  cand exit={cand_run.returncode} stdout={got_out!r}")

        print(f"codegen parity [{BACKEND}]: {agreed} agreed, {diverged} diverged")
        return 1 if diverged else 0


if __name__ == "__main__":
    sys.exit(main())
