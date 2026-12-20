#!/usr/bin/env python3
"""Run the five agent-lab programs and check their acceptance markers.

Usage:
    python scripts/agent_lab_check.py --ae D:/_cache/ae-target/debug/ae.exe

Labs 01-03 run offline. Lab 04 and 05 start a loopback OpenAI-compatible
server so the real provider path is exercised without an API key.
"""

import argparse
import json
import os
import socket
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class OpenAIHandler(BaseHTTPRequestHandler):
    script = []
    statuses = []
    turn = 0
    requests = []
    auth_headers = []

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(length).decode("utf-8", "replace")
        OpenAIHandler.requests.append(body)
        OpenAIHandler.auth_headers.append(self.headers.get("Authorization", ""))
        index = OpenAIHandler.turn
        OpenAIHandler.turn += 1
        code = OpenAIHandler.statuses[min(index, len(OpenAIHandler.statuses) - 1)] if OpenAIHandler.statuses else 200
        if code >= 400:
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Retry-After", "1")
            self.end_headers()
            self.wfile.write(b'{"error":{"message":"retry me"}}')
            self.wfile.flush()
            return
        chunks = OpenAIHandler.script[min(index, len(OpenAIHandler.script) - 1)]
        self.send_response(code)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for chunk in chunks:
            self.wfile.write(("data: " + json.dumps(chunk) + "\n\n").encode())
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()

    def log_message(self, *_args):
        pass


def start_server(script, statuses=None):
    OpenAIHandler.script = script
    OpenAIHandler.statuses = statuses or []
    OpenAIHandler.turn = 0
    OpenAIHandler.requests = []
    OpenAIHandler.auth_headers = []
    port = free_port()
    server = ThreadingHTTPServer(("127.0.0.1", port), OpenAIHandler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, port


class RawSseHandler(BaseHTTPRequestHandler):
    script = []
    turn = 0
    requests = []

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(length).decode("utf-8", "replace")
        RawSseHandler.requests.append(body)
        index = RawSseHandler.turn
        RawSseHandler.turn += 1
        chunks = RawSseHandler.script[min(index, len(RawSseHandler.script) - 1)]
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for chunk in chunks:
            self.wfile.write(chunk.encode())
        self.wfile.flush()

    def log_message(self, *_args):
        pass


class TokenHandler(BaseHTTPRequestHandler):
    requests = []

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(length).decode("utf-8", "replace")
        TokenHandler.requests.append(body)
        payload = json.dumps(
            {"access_token": "refreshed-token", "token_type": "Bearer", "expires_in": 3600}
        ).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)
        self.wfile.flush()

    def log_message(self, *_args):
        pass


def start_token_server():
    TokenHandler.requests = []
    port = free_port()
    server = ThreadingHTTPServer(("127.0.0.1", port), TokenHandler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, port


def start_raw_sse(script):
    RawSseHandler.script = script
    RawSseHandler.turn = 0
    RawSseHandler.requests = []
    port = free_port()
    server = ThreadingHTTPServer(("127.0.0.1", port), RawSseHandler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, port


class McpHttpHandler(BaseHTTPRequestHandler):
    requests = []

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(length).decode("utf-8", "replace")
        McpHttpHandler.requests.append(body)
        try:
            message = json.loads(body)
        except json.JSONDecodeError:
            message = {}
        if "id" not in message:
            self.send_response(202)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        method = message.get("method")
        if method == "initialize":
            result = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "mock-http", "version": "0.1"}}
        elif method == "tools/list":
            result = {"tools": [{"name": "echo", "description": "Echo", "inputSchema": {"type": "object", "properties": {"message": {"type": "string"}}, "required": ["message"]}}]}
        elif method == "tools/call":
            result = {"content": [{"type": "text", "text": "echo:hi"}]}
        else:
            result = {"content": [{"type": "text", "text": "unknown"}]}
        reply = {"jsonrpc": "2.0", "id": message["id"], "result": result}
        payload = json.dumps(reply).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Mcp-Session-Id", "sess-1")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)
        self.wfile.flush()

    def log_message(self, *_args):
        pass


def start_mcp_http():
    McpHttpHandler.requests = []
    port = free_port()
    server = ThreadingHTTPServer(("127.0.0.1", port), McpHttpHandler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, port


def run(ae: str, program: Path, extra_env=None, args=None):
    env = os.environ.copy()
    env.setdefault("AE_CC", "gcc")
    if extra_env:
        env.update(extra_env)
    command = [ae, "run", str(program)]
    if args:
        command.append("--")
        command.extend(args)
    completed = subprocess.run(
        command, cwd=ROOT, env=env, capture_output=True, text=True, timeout=300
    )
    return completed


def check(condition, label, failures):
    status = "ok" if condition else "FAIL"
    print(f"[{status}] {label}")
    if not condition:
        failures.append(label)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--ae", default=os.environ.get("AE_BIN", "ae"))
    options = parser.parse_args()
    candidate = Path(options.ae)
    if not candidate.is_absolute():
        candidate = (ROOT / candidate).resolve()
    if not candidate.exists() and candidate.suffix == "":
        windows_candidate = Path(str(candidate) + ".exe")
        if windows_candidate.exists():
            candidate = windows_candidate
    ae = str(candidate) if candidate.exists() else options.ae
    failures = []

    for name, marker in [
        ("01_tool_registry", "LAB01_OK"),
        ("02_provider_stream", "LAB02_OK"),
        ("03_agent_loop", "LAB03_OK"),
        ("06_mcp_tools", "LAB06_OK"),
        ("07_retry", "LAB07_OK"),
        ("08_subagents", "LAB08_OK"),
        ("09_toolbox", "LAB09_OK"),
    ]:
        result = run(ae, ROOT / "examples" / "agent_lab" / f"{name}.ae")
        check(marker in result.stdout, f"{name} -> {marker}", failures)
        if marker not in result.stdout:
            print(result.stdout[-2000:])
            print(result.stderr[-2000:])

    server, port = start_server(
        [
            [{"choices": [{"delta": {"content": "offline answer"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 5, "completion_tokens": 3}}],
        ]
    )
    try:
        result = run(
            ae,
            ROOT / "examples" / "agent_lab" / "04_connect_provider.ae",
            {
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_PROMPT": "hello",
            },
        )
        check("LAB04_OK" in result.stdout, "04_connect_provider -> LAB04_OK", failures)
        check("TEXT=offline answer" in result.stdout, "04_connect_provider -> streamed text", failures)
        if "LAB04_OK" not in result.stdout:
            print(result.stdout[-2000:])
            print(result.stderr[-2000:])
    finally:
        server.shutdown()

    workspace = Path(tempfile.mkdtemp(prefix="ae-lab05-"))
    (workspace / "note.txt").write_text("hello", encoding="utf-8")
    server, port = start_server(
        [
            [{"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_1", "function": {"name": "read", "arguments": "{\"path\":\"note.txt\"}"}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 20, "completion_tokens": 5}}],
            [{"choices": [{"delta": {"content": "done"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 30, "completion_tokens": 2}}],
        ]
    )
    try:
        result = run(
            ae,
            ROOT / "examples" / "agent_lab" / "05_coding_agent.ae",
            {
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": str(workspace),
                "AE_SESSION": str(workspace / "session.jsonl"),
                "AE_APPROVE": "0",
            },
            ["read note.txt"],
        )
        check("AGENT_DONE" in result.stdout, "05_coding_agent -> AGENT_DONE", failures)
        check("TOOL read -> hello" in result.stdout, "05 dispatch ran the read tool", failures)
        if "AGENT_DONE" not in result.stdout:
            print(result.stdout[-2000:])
            print(result.stderr[-2000:])
    finally:
        server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"content": "resumed"}}]}],
        ]
    )
    try:
        result = run(
            ae,
            ROOT / "examples" / "agent_lab" / "05_coding_agent.ae",
            {
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": str(workspace),
                "AE_SESSION": str(workspace / "session.jsonl"),
                "AE_RESUME": "1",
            },
            ["summarize the previous run"],
        )
        check("AGENT_RESUMED" in result.stdout, "05_coding_agent -> resume marker", failures)
        check(any("Previous session" in request for request in OpenAIHandler.requests), "05_coding_agent -> summary in request", failures)
        if "AGENT_RESUMED" not in result.stdout:
            print(result.stdout[-2000:])
            print(result.stderr[-2000:])
    finally:
        server.shutdown()

    template = Path(tempfile.mkdtemp(prefix="ae-agent-template-"))
    import shutil
    shutil.copytree(ROOT / "examples" / "agent_template", template, dirs_exist_ok=True)
    (template / "note.txt").write_text("template body", encoding="utf-8")
    server, port = start_server(
        [
            [{"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_1", "function": {"name": "read", "arguments": "{\"path\":\"note.txt\"}"}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 20, "completion_tokens": 5}}],
            [{"choices": [{"delta": {"content": "template done"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 30, "completion_tokens": 2}}],
        ]
    )
    try:
        command = [ae, "run", "--", "read note.txt"]
        env = os.environ.copy()
        env.update(
            {
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
            }
        )
        completed = subprocess.run(
            command, cwd=template, env=env, capture_output=True, text=True, timeout=300
        )
        check("AGENT_DONE" in completed.stdout, "agent_template -> AGENT_DONE", failures)
        check("TOOL read -> template body" in completed.stdout, "agent_template -> read tool", failures)
        if "AGENT_DONE" not in completed.stdout:
            print(completed.stdout[-2000:])
            print(completed.stderr[-2000:])
    finally:
        server.shutdown()

    cli = Path(tempfile.mkdtemp(prefix="ae-agent-cli-"))
    shutil.copytree(ROOT / "examples" / "agent_cli", cli, dirs_exist_ok=True)
    (cli / "note.txt").write_text("cli body", encoding="utf-8")
    dry = subprocess.run(
        [ae, "run"],
        cwd=cli,
        env={**os.environ, "AE_STD": str(ROOT / "std"), "AE_DRY_RUN": "1", "AE_WORKSPACE": "."},
        capture_output=True,
        text=True,
        timeout=300,
    )
    check("DRY_RUN_OK" in dry.stdout, "agent_cli -> dry run", failures)
    check("tools=13" in dry.stdout, "agent_cli -> complete toolbox", failures)
    help_run = subprocess.run(
        [ae, "run", "--", "--help"],
        cwd=cli,
        env={**os.environ, "AE_STD": str(ROOT / "std"), "AE_WORKSPACE": "."},
        capture_output=True,
        text=True,
        timeout=300,
    )
    check("usage: ae run" in help_run.stdout and "AE_DRY_RUN" in help_run.stdout, "agent_cli -> help text", failures)
    legacy = subprocess.run(
        [ae, "run", "--legacy"],
        cwd=cli,
        env={**os.environ, "AE_STD": str(ROOT / "std"), "AE_DRY_RUN": "1", "AE_WORKSPACE": "."},
        capture_output=True,
        text=True,
        timeout=300,
    )
    check("DRY_RUN_OK" in legacy.stdout, "agent_cli -> legacy dry run", failures)
    checked_dry = subprocess.run(
        [ae, "run"],
        cwd=cli,
        env={**os.environ, "AE_STD": str(ROOT / "std"), "AE_DRY_RUN": "1", "AE_WORKSPACE": ".", "AE_BIN": ae, "AE_OUTLINE": "1"},
        capture_output=True,
        text=True,
        timeout=300,
    )
    check("AGENT_CHECK_TOOL=1" in checked_dry.stdout, "agent_cli -> check tool registered", failures)
    check("AGENT_OUTLINE_TOOL=1" in checked_dry.stdout, "agent_cli -> outline tool registered", failures)
    check("tools=15" in checked_dry.stdout, "agent_cli -> optional tool inventory", failures)
    if "DRY_RUN_OK" not in dry.stdout:
        print(dry.stdout[-2000:])
        print(dry.stderr[-2000:])
    built = cli / ("agent-cli.exe" if os.name == "nt" else "agent-cli")
    build = subprocess.run(
        [ae, "build", "-o", str(built), "--release"],
        cwd=cli,
        env={**os.environ, "AE_STD": str(ROOT / "std")},
        capture_output=True,
        text=True,
        timeout=600,
    )
    check(built.is_file(), "agent_cli -> standalone build", failures)
    if built.is_file():
        standalone = subprocess.run(
            [str(built)],
            cwd=cli,
            env={**os.environ, "AE_STD": str(ROOT / "std"), "AE_DRY_RUN": "1", "AE_WORKSPACE": "."},
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("DRY_RUN_OK" in standalone.stdout, "agent_cli -> standalone dry run", failures)
        if "DRY_RUN_OK" not in standalone.stdout:
            print(standalone.stdout[-2000:])
            print(standalone.stderr[-2000:])
    else:
        print(build.stdout[-2000:])
        print(build.stderr[-2000:])
    server, port = start_server(
        [
            [{"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_1", "function": {"name": "read", "arguments": "{\"path\":\"note.txt\"}"}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 20, "completion_tokens": 5}}],
            [{"choices": [{"delta": {"content": "cli answer"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 30, "completion_tokens": 2}}],
        ]
    )
    try:
        completed = subprocess.run(
            [ae, "run", "--", "read note.txt"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_MAX_TURNS": "4",
                "AE_TRACE": str(cli / "trace.jsonl"),
                "AE_EVENTS": str(cli / "events.jsonl"),
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("AGENT_DONE" in completed.stdout, "agent_cli -> AGENT_DONE", failures)
        check("TOOL read -> cli body" in completed.stdout, "agent_cli -> read tool", failures)
        check("cli answer" in completed.stdout, "agent_cli -> streamed text", failures)
        check((cli / "trace.jsonl").exists() and (cli / "trace.jsonl").stat().st_size > 0, "agent_cli -> trace file", failures)
        check((cli / "events.jsonl").exists() and (cli / "events.jsonl").stat().st_size > 0, "agent_cli -> event file", failures)
        if "AGENT_DONE" not in completed.stdout or "TOOL read -> cli body" not in completed.stdout:
            print(completed.stdout[-2000:])
            print(completed.stderr[-2000:])
    finally:
        server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"content": "oauth answer"}}]}],
        ]
    )
    try:
        oauth_store = cli / "oauth.json"
        oauth_store.write_text(
            '{"access_token":"oauth-lab-token","refresh_token":"r",'
            '"token_type":"Bearer","scope":"","expires_in":3600,'
            '"expires_at_ms":9999999999999,"error":""}\n',
            encoding="utf-8",
        )
        oauth_run = subprocess.run(
            [ae, "run", "--", "oauth check"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "",
                "AE_OAUTH_STORE": str(oauth_store),
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("AGENT_OAUTH status=1" in oauth_run.stdout, "agent_cli -> OAuth store loaded", failures)
        check("oauth answer" in oauth_run.stdout, "agent_cli -> OAuth request completed", failures)
        check(
            any(header == "Bearer oauth-lab-token" for header in OpenAIHandler.auth_headers),
            "agent_cli -> OAuth bearer header",
            failures,
        )
        if "oauth answer" not in oauth_run.stdout:
            print(oauth_run.stdout[-2000:])
            print(oauth_run.stderr[-2000:])
    finally:
        server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"content": "oauth refreshed"}}]}],
        ]
    )
    token_server, token_port = start_token_server()
    try:
        expiring_store = cli / "oauth-expired.json"
        expiring_store.write_text(
            '{"access_token":"expired-token","refresh_token":"refresh-token",'
            '"token_type":"Bearer","scope":"","expires_in":0,'
            '"expires_at_ms":1,"error":""}\n',
            encoding="utf-8",
        )
        refresh_run = subprocess.run(
            [ae, "run", "--", "oauth refresh"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "",
                "AE_OAUTH_STORE": str(expiring_store),
                "AE_OAUTH_TOKEN_ENDPOINT": f"http://127.0.0.1:{token_port}/token",
                "AE_OAUTH_CLIENT_ID": "client",
                "AE_OAUTH_SCOPE": "",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("AGENT_OAUTH status=2" in refresh_run.stdout, "agent_cli -> OAuth refresh status", failures)
        check("oauth refreshed" in refresh_run.stdout, "agent_cli -> OAuth refresh request completed", failures)
        check(
            any(header == "Bearer refreshed-token" for header in OpenAIHandler.auth_headers),
            "agent_cli -> OAuth refreshed bearer header",
            failures,
        )
        check(
            any("grant_type=refresh_token" in request and "refresh_token=refresh-token" in request for request in TokenHandler.requests),
            "agent_cli -> OAuth token endpoint request",
            failures,
        )
        if "oauth refreshed" not in refresh_run.stdout:
            print(refresh_run.stdout[-2000:])
            print(refresh_run.stderr[-2000:])
    finally:
        server.shutdown()
        token_server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"content": "oauth recovered"}}]}],
        ],
        statuses=[401, 200],
    )
    token_server, token_port = start_token_server()
    try:
        recovery_store = cli / "oauth-recovery.json"
        recovery_store.write_text(
            '{"access_token":"stale-token","refresh_token":"recovery-token",'
            '"token_type":"Bearer","scope":"","expires_in":3600,'
            '"expires_at_ms":9999999999999,"error":""}\n',
            encoding="utf-8",
        )
        recovery_run = subprocess.run(
            [ae, "run", "--", "oauth recovery"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "",
                "AE_OAUTH_STORE": str(recovery_store),
                "AE_OAUTH_TOKEN_ENDPOINT": f"http://127.0.0.1:{token_port}/token",
                "AE_OAUTH_CLIENT_ID": "client",
                "AE_OAUTH_SCOPE": "",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("AGENT_OAUTH_REFRESHED=1" in recovery_run.stdout, "agent_cli -> OAuth 401 refresh marker", failures)
        check("oauth recovered" in recovery_run.stdout, "agent_cli -> OAuth 401 recovery completed", failures)
        check(
            any(header == "Bearer refreshed-token" for header in OpenAIHandler.auth_headers),
            "agent_cli -> OAuth 401 refreshed header",
            failures,
        )
        check(
            any("refresh_token=recovery-token" in request for request in TokenHandler.requests),
            "agent_cli -> OAuth 401 token request",
            failures,
        )
        if "oauth recovered" not in recovery_run.stdout:
            print(recovery_run.stdout[-2000:])
            print(recovery_run.stderr[-2000:])
    finally:
        server.shutdown()
        token_server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"content": "resumed cli"}}]}],
        ]
    )
    try:
        resumed = subprocess.run(
            [ae, "run", "--", "continue the previous task"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_RESUME": "1",
                "AE_MAX_TURNS": "2",
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("AGENT_RESUMED" in resumed.stdout, "agent_cli -> session resume", failures)
        check("AGENT_CONTEXT_RESTORED=" in resumed.stdout, "agent_cli -> context restore", failures)
        check(any("Previous session" in request for request in OpenAIHandler.requests), "agent_cli -> resume summary in request", failures)
        if "AGENT_RESUMED" not in resumed.stdout:
            print(resumed.stdout[-2000:])
            print(resumed.stderr[-2000:])
    finally:
        server.shutdown()

    shutil.copy(ROOT / "tests" / "run" / "mcp_stdio_mock.ps1", cli)
    shutil.copy(ROOT / "tests" / "run" / "mcp_stdio_mock.sh", cli)
    mcp_command = "sh mcp_stdio_mock.sh"
    if os.name == "nt":
        mcp_command = "powershell -NoProfile -ExecutionPolicy Bypass -File mcp_stdio_mock.ps1"
    server, port = start_server(
        [
            [{"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_mcp", "function": {"name": "echo", "arguments": "{\"message\":\"hi\"}"}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 10, "completion_tokens": 2}}],
            [{"choices": [{"delta": {"content": "mcp done"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 20, "completion_tokens": 2}}],
        ]
    )
    try:
        mcp_run = subprocess.run(
            [ae, "run", "--", "call the mcp echo tool"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_MAX_TURNS": "3",
                "AE_MCP_COMMAND": mcp_command,
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("AGENT_MCP_TOOLS=2" in mcp_run.stdout, "agent_cli -> MCP tools discovered", failures)
        check("TOOL echo -> echo:hi" in mcp_run.stdout, "agent_cli -> MCP tool call", failures)
        check("AGENT_DONE" in mcp_run.stdout, "agent_cli -> MCP run completes", failures)
        if "AGENT_DONE" not in mcp_run.stdout or "TOOL echo -> echo:hi" not in mcp_run.stdout:
            print(mcp_run.stdout[-2000:])
            print(mcp_run.stderr[-2000:])
    finally:
        server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_write", "function": {"name": "write", "arguments": "{\"path\":\"out.txt\",\"content\":\"created\"}"}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 10, "completion_tokens": 2}}],
            [{"choices": [{"delta": {"content": "write done"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 20, "completion_tokens": 2}}],
        ]
    )
    try:
        write_run = subprocess.run(
            [ae, "run", "--", "create out.txt"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_APPROVE": "1",
                "AE_MAX_TURNS": "3",
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("TOOL write -> ok: wrote" in write_run.stdout, "agent_cli -> approved write", failures)
        check((cli / "out.txt").is_file() and (cli / "out.txt").read_text(encoding="utf-8") == "created", "agent_cli -> write result on disk", failures)
        if "TOOL write -> ok: wrote" not in write_run.stdout:
            print(write_run.stdout[-2000:])
            print(write_run.stderr[-2000:])
    finally:
        server.shutdown()

    (cli / "restore.txt").write_text("orig", encoding="utf-8")
    server, port = start_server(
        [
            [{"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_edit", "function": {"name": "write", "arguments": "{\"path\":\"restore.txt\",\"content\":\"changed\"}"}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 10, "completion_tokens": 2}}],
            [{"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_undo", "function": {"name": "undo", "arguments": "{\"action\":\"restore\"}"}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 20, "completion_tokens": 2}}],
            [{"choices": [{"delta": {"content": "undo done"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 30, "completion_tokens": 2}}],
        ]
    )
    try:
        undo_run = subprocess.run(
            [ae, "run", "--", "change then undo"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_APPROVE": "1",
                "AE_MAX_TURNS": "4",
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("TOOL undo -> ok: restored=1" in undo_run.stdout, "agent_cli -> undo tool", failures)
        check((cli / "restore.txt").read_text(encoding="utf-8") == "orig", "agent_cli -> undo restores content", failures)
        if "TOOL undo -> ok: restored=1" not in undo_run.stdout:
            print(undo_run.stdout[-2000:])
            print(undo_run.stderr[-2000:])
    finally:
        server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_ask", "function": {"name": "write", "arguments": "{\"path\":\"interactive.txt\",\"content\":\"approved\"}"}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 10, "completion_tokens": 2}}],
            [{"choices": [{"delta": {"content": "approved write done"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 20, "completion_tokens": 2}}],
        ]
    )
    try:
        ask_run = subprocess.run(
            [ae, "run", "--", "create interactive.txt"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_INTERACTIVE": "1",
                "AE_MAX_TURNS": "3",
            },
            input="y\n",
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("approve write? [y/N]" in ask_run.stdout, "agent_cli -> interactive approval prompt", failures)
        check("TOOL write -> ok: wrote" in ask_run.stdout, "agent_cli -> interactive approval executes", failures)
        check((cli / "interactive.txt").is_file() and (cli / "interactive.txt").read_text(encoding="utf-8") == "approved", "agent_cli -> interactive approval on disk", failures)
        if "TOOL write -> ok: wrote" not in ask_run.stdout:
            print(ask_run.stdout[-2000:])
            print(ask_run.stderr[-2000:])
    finally:
        server.shutdown()

    anthropic_tool = [
        'event: message_start\ndata: {"type":"message_start","message":{"usage":{"input_tokens":10,"output_tokens":1}}}\n\n',
        'event: content_block_start\ndata: {"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"read"}}\n\n',
        'event: content_block_delta\ndata: {"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\\"path\\":\\"note.txt\\"}"}}\n\n',
        'event: content_block_stop\ndata: {"type":"content_block_stop","index":0}\n\n',
        'event: message_delta\ndata: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":5}}\n\n',
        'event: message_stop\ndata: {"type":"message_stop"}\n\n',
    ]
    anthropic_text = [
        'event: message_start\ndata: {"type":"message_start","message":{"usage":{"input_tokens":20,"output_tokens":1}}}\n\n',
        'event: content_block_start\ndata: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}\n\n',
        'event: content_block_delta\ndata: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"anthropic answer"}}\n\n',
        'event: content_block_stop\ndata: {"type":"content_block_stop","index":0}\n\n',
        'event: message_delta\ndata: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}\n\n',
        'event: message_stop\ndata: {"type":"message_stop"}\n\n',
    ]
    server, port = start_raw_sse([anthropic_tool, anthropic_text])
    try:
        anthropic_run = subprocess.run(
            [ae, "run", "--", "read note.txt"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "claude-test",
                "AE_PROVIDER": "anthropic",
                "AE_WORKSPACE": ".",
                "AE_MAX_TURNS": "3",
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("TOOL read -> cli body" in anthropic_run.stdout, "agent_cli -> anthropic tool call", failures)
        check("anthropic answer" in anthropic_run.stdout, "agent_cli -> anthropic text", failures)
        check("AGENT_DONE" in anthropic_run.stdout, "agent_cli -> anthropic completes", failures)
        check(
            bool(RawSseHandler.requests)
            and '"input_schema"' in RawSseHandler.requests[0]
            and '"type":"function"' not in RawSseHandler.requests[0],
            "agent_cli -> anthropic tool schema shape",
            failures,
        )
        if "AGENT_DONE" not in anthropic_run.stdout:
            print(anthropic_run.stdout[-2000:])
            print(anthropic_run.stderr[-2000:])
    finally:
        server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_chat", "function": {"name": "read", "arguments": "{\"path\":\"note.txt\"}"}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 10, "completion_tokens": 2}}],
            [{"choices": [{"delta": {"content": "first done"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 20, "completion_tokens": 2}}],
            [{"choices": [{"delta": {"content": "second done"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 30, "completion_tokens": 2}}],
        ]
    )
    try:
        chat_run = subprocess.run(
            [ae, "run", "--", "read note.txt"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_SYSTEM": "custom system prompt",
                "AE_WORKSPACE": ".",
                "AE_MAX_TURNS": "4",
                "AE_CHAT": "1",
            },
            input="/clear\n/model mock-model-2\n/status\n/history\n/compact\ntell me more\n",
            capture_output=True,
            text=True,
            timeout=300,
        )
        check(chat_run.stdout.count("AGENT_DONE") == 2, "agent_cli -> two chat turns", failures)
        check("first done" in chat_run.stdout and "second done" in chat_run.stdout, "agent_cli -> chat answers", failures)
        check(any("tell me more" in request for request in OpenAIHandler.requests), "agent_cli -> chat prompt in request", failures)
        check(any("custom system prompt" in request for request in OpenAIHandler.requests), "agent_cli -> custom system prompt", failures)
        check("SESSION messages=" in chat_run.stdout, "agent_cli -> chat status command", failures)
        check("user:" in chat_run.stdout or "assistant:" in chat_run.stdout, "agent_cli -> chat history command", failures)
        check("SESSION_CLEARED" in chat_run.stdout, "agent_cli -> chat clear command", failures)
        check("SESSION_COMPACTED dropped=" in chat_run.stdout, "agent_cli -> chat compact command", failures)
        check(any("mock-model-2" in request for request in OpenAIHandler.requests), "agent_cli -> chat model command", failures)
        if "second done" not in chat_run.stdout or "SESSION messages=" not in chat_run.stdout:
            print(chat_run.stdout[-2000:])
            print(chat_run.stderr[-2000:])
    finally:
        server.shutdown()

    gemini_tool = [
        'data: {"candidates":[{"content":{"parts":[{"text":"Hel"},{"functionCall":{"id":"gcall_1","name":"read","args":{"path":"note.txt"}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":2}}\n\n',
    ]
    gemini_text = [
        'data: {"candidates":[{"content":{"parts":[{"text":"gemini answer"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":20,"candidatesTokenCount":3}}\n\n',
    ]
    server, port = start_raw_sse([gemini_tool, gemini_text])
    try:
        gemini_run = subprocess.run(
            [ae, "run", "--", "read note.txt"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "gemini-test",
                "AE_PROVIDER": "gemini",
                "AE_WORKSPACE": ".",
                "AE_MAX_TURNS": "3",
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("TOOL read -> cli body" in gemini_run.stdout, "agent_cli -> gemini tool call", failures)
        check("gemini answer" in gemini_run.stdout, "agent_cli -> gemini text", failures)
        check("AGENT_DONE" in gemini_run.stdout, "agent_cli -> gemini completes", failures)
        check(
            bool(RawSseHandler.requests)
            and '"functionDeclarations"' in RawSseHandler.requests[0]
            and '"input_schema"' not in RawSseHandler.requests[0],
            "agent_cli -> gemini tool schema shape",
            failures,
        )
        if "AGENT_DONE" not in gemini_run.stdout:
            print(gemini_run.stdout[-2000:])
            print(gemini_run.stderr[-2000:])
    finally:
        server.shutdown()

    responses_tool = [
        'event: response.output_text.delta\ndata: {"type":"response.output_text.delta","delta":"Hel"}\n\n',
        'event: response.output_item.added\ndata: {"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","id":"fc_1","call_id":"call_2","name":"read","arguments":""}}\n\n',
        'event: response.function_call_arguments.delta\ndata: {"type":"response.function_call_arguments.delta","item_id":"fc_1","delta":"{\\"path\\":\\"note.txt\\"}"}\n\n',
        'event: response.function_call_arguments.done\ndata: {"type":"response.function_call_arguments.done","item_id":"fc_1","arguments":"{\\"path\\":\\"note.txt\\"}"}\n\n',
        'event: response.completed\ndata: {"type":"response.completed","response":{"usage":{"input_tokens":10,"output_tokens":2}}}\n\n',
    ]
    responses_text = [
        'event: response.output_text.delta\ndata: {"type":"response.output_text.delta","delta":"responses answer"}\n\n',
        'event: response.completed\ndata: {"type":"response.completed","response":{"usage":{"input_tokens":20,"output_tokens":3}}}\n\n',
    ]
    server, port = start_raw_sse([responses_tool, responses_text])
    try:
        responses_run = subprocess.run(
            [ae, "run", "--", "read note.txt"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "responses-test",
                "AE_PROVIDER": "openai-responses",
                "AE_WORKSPACE": ".",
                "AE_MAX_TURNS": "3",
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("TOOL read -> cli body" in responses_run.stdout, "agent_cli -> responses tool call", failures)
        check("responses answer" in responses_run.stdout, "agent_cli -> responses text", failures)
        check("AGENT_DONE" in responses_run.stdout, "agent_cli -> responses completes", failures)
        check(
            bool(RawSseHandler.requests)
            and '"type":"function"' in RawSseHandler.requests[0]
            and '"function":{' not in RawSseHandler.requests[0],
            "agent_cli -> responses tool schema shape",
            failures,
        )
        if "AGENT_DONE" not in responses_run.stdout:
            print(responses_run.stdout[-2000:])
            print(responses_run.stderr[-2000:])
    finally:
        server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_budget", "function": {"name": "read", "arguments": "{\"path\":\"note.txt\"}"}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 10, "completion_tokens": 2}}],
            [{"choices": [{"delta": {"content": "unexpected extra turn"}, "finish_reason": "stop"}]}],
        ]
    )
    try:
        budget_run = subprocess.run(
            [ae, "run", "--", "read note.txt"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_MAX_TURNS": "1",
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("AGENT_FAILED stopped: max_turns" in budget_run.stdout, "agent_cli -> turn budget stops", failures)
        check(budget_run.returncode == 1, "agent_cli -> turn budget exit code", failures)
        if "AGENT_FAILED stopped: max_turns" not in budget_run.stdout:
            print(budget_run.stdout[-2000:])
            print(budget_run.stderr[-2000:])
    finally:
        server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"content": "placeholder"}}]}],
            [{"choices": [{"delta": {"content": "retried answer"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 5, "completion_tokens": 2}}],
        ],
        statuses=[500, 200],
    )
    try:
        retry_run = subprocess.run(
            [ae, "run", "--", "retry please"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_RETRY_MAX": "2",
                "AE_RETRY_BASE_MS": "10",
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("retried answer" in retry_run.stdout, "agent_cli -> retry recovers", failures)
        check("AGENT_DONE" in retry_run.stdout, "agent_cli -> retry completes", failures)
        check(len(OpenAIHandler.requests) == 2, "agent_cli -> retry request count", failures)
        if "AGENT_DONE" not in retry_run.stdout:
            print(retry_run.stdout[-2000:])
            print(retry_run.stderr[-2000:])
    finally:
        server.shutdown()

    mcp_http_server, mcp_http_port = start_mcp_http()
    openai_server, port = start_server(
        [
            [{"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_http_mcp", "function": {"name": "echo", "arguments": "{\"message\":\"hi\"}"}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 10, "completion_tokens": 2}}],
            [{"choices": [{"delta": {"content": "http mcp done"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 20, "completion_tokens": 2}}],
        ]
    )
    try:
        http_mcp_run = subprocess.run(
            [ae, "run", "--", "use the mcp echo tool"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_MAX_TURNS": "3",
                "AE_MCP_URL": f"http://127.0.0.1:{mcp_http_port}/mcp",
                "AE_MCP_AUTH": "Bearer test",
            },
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("AGENT_MCP_HTTP_TOOLS=1" in http_mcp_run.stdout, "agent_cli -> HTTP MCP discovery", failures)
        check("TOOL echo -> echo:hi" in http_mcp_run.stdout, "agent_cli -> HTTP MCP tool call", failures)
        check("AGENT_DONE" in http_mcp_run.stdout, "agent_cli -> HTTP MCP completes", failures)
        if "AGENT_DONE" not in http_mcp_run.stdout:
            print(http_mcp_run.stdout[-2000:])
            print(http_mcp_run.stderr[-2000:])
    finally:
        openai_server.shutdown()
        mcp_http_server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"content": "tui path answer"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 1, "completion_tokens": 1}}],
        ]
    )
    try:
        tui_run = subprocess.run(
            [ae, "run"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_MAX_TURNS": "1",
                "AE_CHAT": "1",
                "AE_TUI": "1",
            },
            input="hello\n",
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("tui path answer" in tui_run.stdout, "agent_cli -> TUI prompt answer", failures)
        check("AGENT_DONE" in tui_run.stdout, "agent_cli -> TUI prompt completes", failures)
        if "AGENT_DONE" not in tui_run.stdout:
            print(tui_run.stdout[-2000:])
            print(tui_run.stderr[-2000:])
    finally:
        server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"content": "tui single answer"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 1, "completion_tokens": 1}}],
        ]
    )
    try:
        tui_single = subprocess.run(
            [ae, "run"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_MAX_TURNS": "1",
                "AE_TUI": "1",
            },
            input="hello\n",
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("tui single answer" in tui_single.stdout, "agent_cli -> TUI first task", failures)
        check(tui_single.returncode == 0, "agent_cli -> TUI first task exit", failures)
        if "tui single answer" not in tui_single.stdout:
            print(tui_single.stdout[-2000:])
            print(tui_single.stderr[-2000:])
    finally:
        server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_tui_ask", "function": {"name": "write", "arguments": "{\"path\":\"tui_approved.txt\",\"content\":\"tui ok\"}"}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 10, "completion_tokens": 2}}],
            [{"choices": [{"delta": {"content": "tui approval done"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 20, "completion_tokens": 2}}],
        ]
    )
    try:
        tui_ask = subprocess.run(
            [ae, "run", "--", "create tui_approved.txt"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_MAX_TURNS": "3",
                "AE_INTERACTIVE": "1",
                "AE_TUI": "1",
            },
            input="y\n",
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("TOOL write -> ok: wrote" in tui_ask.stdout, "agent_cli -> TUI approval executes", failures)
        check((cli / "tui_approved.txt").is_file() and (cli / "tui_approved.txt").read_text(encoding="utf-8") == "tui ok", "agent_cli -> TUI approval on disk", failures)
        if "TOOL write -> ok: wrote" not in tui_ask.stdout:
            print(tui_ask.stdout[-2000:])
            print(tui_ask.stderr[-2000:])
    finally:
        server.shutdown()

    server, port = start_server(
        [
            [{"choices": [{"delta": {"content": "tui screen answer"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 1, "completion_tokens": 1}}],
        ]
    )
    try:
        tui_screen = subprocess.run(
            [ae, "run"],
            cwd=cli,
            env={
                **os.environ,
                "AE_STD": str(ROOT / "std"),
                "AE_API_KEY": "test",
                "AE_BASE_URL": f"http://127.0.0.1:{port}",
                "AE_MODEL": "mock-model",
                "AE_WORKSPACE": ".",
                "AE_MAX_TURNS": "1",
                "AE_CHAT": "1",
                "AE_TUI_SCREEN": "1",
            },
            input="screen task\n\n",
            capture_output=True,
            text=True,
            timeout=300,
        )
        check("tui screen answer" in tui_screen.stdout, "agent_cli -> TUI screen answer", failures)
        check("AGENT_DONE" in tui_screen.stdout, "agent_cli -> TUI screen completes", failures)
        check(tui_screen.returncode == 0, "agent_cli -> TUI screen exit", failures)
        check("\x1b[?1049h" not in tui_screen.stdout, "agent_cli -> TUI screen pipe fallback", failures)
        if "AGENT_DONE" not in tui_screen.stdout:
            print(tui_screen.stdout[-2000:])
            print(tui_screen.stderr[-2000:])
    finally:
        server.shutdown()

    if failures:
        print(f"\n{len(failures)} check(s) failed: " + ", ".join(failures))
        return 1
    print("\nall agent-lab checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
