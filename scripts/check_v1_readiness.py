"""Check the nine blueprint rows for source and fixture presence only."""
import argparse
import json
from pathlib import Path

if __package__:
    from .agent_brief import open_issues
else:
    import sys
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from agent_brief import open_issues

ROOT = Path(__file__).resolve().parents[1]


def crates(*names):
    return tuple(f"crates/ae-{name}/{file}" for name in names
                 for file in ("Cargo.toml", "src/lib.rs"))


def modules(*names):
    return tuple(f"std/{name}.ae" for name in names)


def runs(*names):
    return tuple(f"tests/run/{name}.{ext}" for name in names
                 for ext in ("ae", "stdout"))


# Each row requires every source and every representative fixture.
MATRIX = {
    "Types and packages": (
        crates("resolve", "hir", "ty", "mir"),
        ("tests/package_mvs_tests.rs", "tests/generic_inference_p25.rs")),
    "Workspace edits": (
        modules("std/fs", "std/fs_atomic", "std/fs_link"),
        runs("fs_atomic", "fs_link", "tool_policy_symlink")),
    "Commands": (
        modules("std/process"), runs("process_module_surface", "proc_run_cancel")),
    "Model transport": (
        modules("net/http", "net/http_stream", "net/tls"),
        runs("http_stream_framing", "http_stream_sse", "http_stream_cancel")),
    "Structured data": (
        modules("std/json_read", "std/json_builder", "std/jsonl"),
        runs("json_value", "jsonl")),
    "Policy": (
        modules("std/tool_policy", "std/tool_schema", "std/agent_approval"),
        runs("tool_policy", "agent_approval")),
    "Concurrency": (
        modules("std/task/pool", "std/sync/chan", "std/sync/cancel"),
        runs("pool_blocking_io", "chan_cancel")),
    "Errors and recovery": (
        modules("core/error_chain", "std/agent_checkpoint"),
        runs("error_chain", "agent_checkpoint")),
    "Developer tools": (
        ("Cargo.toml", "src/main.rs", *crates("query", "lsp")),
        ("tests/daily_dev_workflow.rs", "tests/lsp_server.rs")),
}


def inspect_files(root, paths):
    problems = {}
    for path in paths:
        file = root / path
        try:
            if not file.is_file():
                problems[path] = "missing or not a file"
            elif not file.read_bytes().strip():
                problems[path] = "empty"
        except OSError as exc:
            problems[path] = str(exc)
    return problems


def check(root):
    rows = {}
    for name, (sources, fixtures) in MATRIX.items():
        errors = {**inspect_files(root, sources), **inspect_files(root, fixtures)}
        rows[name] = {"ok": not errors, "problems": errors}
    blockers = open_issues(root)
    return {
        "structural_ok": all(row["ok"] for row in rows.values()),
        "capabilities": rows,
        "open_issues": blockers,
        "release_status": "blocked" if blockers else "unverified",
    }


def main(argv=None, root=ROOT):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    report = check(root)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print("Structural checks only (fixtures are not executed)")
        for name, row in report["capabilities"].items():
            print("PASS" if row["ok"] else "FAIL", name)
            for path, problem in row["problems"].items():
                print(f"  {path}: {problem}")
        print("Release:", report["release_status"])
        for issue in report["open_issues"]:
            print(issue["priority"], issue["id"], issue["finding"])
    return int(not report["structural_ok"])


if __name__ == "__main__":
    raise SystemExit(main())

