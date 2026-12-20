#!/usr/bin/env python3
"""PTY smoke test for the `AE_TUI_SCREEN` alternate-screen path.

The regular agent-lab check only exercises the piped-input fallback.  This
driver gives the CLI a real pseudo-terminal, answers one loopback model turn,
and verifies the alternate-screen entry/exit sequences and status bar.

Usage:
    python3 scripts/agent_tui_pty_check.py --agent /tmp/agent-cli

Linux/macOS only: the `pty` module is not available on Windows.
"""

import argparse
import fcntl
import os
import pty
import select
import struct
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from agent_lab_check import start_server  # noqa: E402


def wait_for(fd: int, needle: str, timeout: float, collected: bytearray) -> bool:
    """Read until `needle` appears; returns False on timeout/EOF."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        ready, _, _ = select.select([fd], [], [], 0.1)
        if not ready:
            continue
        try:
            data = os.read(fd, 65536)
        except OSError:
            break
        if not data:
            break
        collected.extend(data)
        if needle.encode() in collected:
            return True
    return needle.encode() in collected


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--agent", required=True, help="compiled agent_cli executable")
    options = parser.parse_args()

    agent = Path(options.agent).resolve()
    if not agent.exists():
        print(f"agent executable not found: {agent}")
        return 2

    server, port = start_server(
        [
            [{"choices": [{"delta": {"content": "tui pty answer"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 1, "completion_tokens": 1}}],
        ]
    )
    workspace = Path(tempfile.mkdtemp(prefix="ae-tui-pty-"))
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))

    env = {
        **os.environ,
        "AE_STD": str(ROOT / "std"),
        "AE_API_KEY": "test",
        "AE_BASE_URL": f"http://127.0.0.1:{port}",
        "AE_MODEL": "mock-model",
        "AE_WORKSPACE": ".",
        "AE_MAX_TURNS": "1",
        "AE_CHAT": "1",
        "AE_TUI_SCREEN": "1",
    }
    proc = subprocess.Popen(
        [str(agent)],
        cwd=workspace,
        env=env,
        stdin=slave,
        stdout=slave,
        stderr=slave,
        close_fds=True,
    )
    os.close(slave)
    output = bytearray()
    try:
        entered = wait_for(master, "\x1b[?1049h", 10, output)
        os.write(master, b"screen pty task\n")
        answered = wait_for(master, "AGENT_DONE", 20, output)
        # A blank line ends AE_CHAT after the task; the screen leaves on exit.
        if answered:
            os.write(master, b"\n")
        exited = wait_for(master, "\x1b[?1049l", 10, output)
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)
        # Drain whatever is left without waiting for a quiet period: the
        # prompt redraws every 200 ms, so a quiet-period heuristic never fires.
        while select.select([master], [], [], 0)[0]:
            try:
                data = os.read(master, 65536)
            except OSError:
                break
            if not data:
                break
            output.extend(data)
    finally:
        server.shutdown()
        os.close(master)

    text = output.decode("utf-8", "replace")
    checks = [
        ("alternate screen entry", entered),
        ("alternate screen exit", exited),
        ("model answer", "tui pty answer" in text),
        ("status bar", "ae-agent" in text and "mock-model" in text),
        ("agent done", "AGENT_DONE" in text),
        ("exit code", proc.returncode == 0),
    ]
    failed = [name for name, ok in checks if not ok]
    for name, ok in checks:
        print(f"[{'ok' if ok else 'FAIL'}] {name}")
    if failed:
        print("\n--- captured PTY output (last 4000 chars) ---")
        print(text[-4000:])
        print(f"\n{len(failed)} check(s) failed: " + ", ".join(failed))
        return 1
    print("\nall TUI PTY checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
