#!/usr/bin/env python3
"""PTY smoke for the all-Rust `plasma`: a mock OpenAI-compatible cell, isolated
XDG directories and a real pty. Covers launch, streaming, a permission
approval, an allow-always grant, a `!` shell command, interrupt, quit,
terminal restore and registration cleanup.

    cargo build -p plasma-cli -p plasma-tui
    script/smoke/plasma-rust-smoke.py            # target/debug
    PLASMA_BIN=target/release/plasma script/smoke/plasma-rust-smoke.py
"""

import base64
import faulthandler
import fcntl
import http.server
import json
import os
import pty
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
COLS, ROWS = 100, 30


def sse(obj):
    return f"data: {json.dumps(obj)}\n\n".encode()


def text_chunks(*parts):
    out = [sse({"choices": [{"index": 0, "delta": {"content": p}}]}) for p in parts]
    out.append(sse({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}))
    out.append(sse({"choices": [], "usage": {"prompt_tokens": 12, "completion_tokens": 4}}))
    out.append(b"data: [DONE]\n\n")
    return out


def tool_chunks(name, args):
    call = {"index": 0, "id": "call_1", "type": "function", "function": {"name": name, "arguments": json.dumps(args)}}
    return [
        sse({"choices": [{"index": 0, "delta": {"tool_calls": [call]}}]}),
        sse({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]}),
        b"data: [DONE]\n\n",
    ]


class Mock(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")
        msgs = body.get("messages", [])
        last_user = next((m for m in reversed(msgs) if m.get("role") == "user"), {})
        user = json.dumps(last_user.get("content", ""))
        tool_done = msgs and msgs[-1].get("role") == "tool"
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.end_headers()
        if "Session goal:" in user:
            self.wfile.write(b"".join(text_chunks("Working on it.")))
            self.wfile.flush()
            return
        if "Continue working toward the session goal" in user:
            self.wfile.write(b"".join(text_chunks("All done.\n", "GOAL COMPLETE")))
            self.wfile.flush()
            return
        if "hang" in user and not tool_done:
            self.wfile.write(sse({"choices": [{"index": 0, "delta": {"content": "partial answer"}}]}))
            self.wfile.flush()
            time.sleep(30)
            return
        if "spawn" in user and not tool_done:
            chunks = tool_chunks(
                "agent",
                {
                    "subagent_type": "general-purpose",
                    "description": "helper job",
                    "prompt": "say hi",
                    "run_in_background": True,
                },
            )
        elif "file" in user and not tool_done:
            content = "always" if "always" in user else "again" if "again" in user else "ok"
            chunks = tool_chunks("write", {"path": "smoke.txt", "content": content})
        elif tool_done:
            chunks = text_chunks("File ", "written.")
        else:
            chunks = text_chunks("Hello ", "from ", "mock.")
        for c in chunks:
            self.wfile.write(c)
            self.wfile.flush()


def skipped_match(hay, want):
    """Whether `want` occurs in `hay`, where NUL is a cell a repaint skipped:
    it matches any one character and may also stand between two of them. One
    pass, linear in `hay`; a regex for the same rule backtracks exponentially
    when a long needle is absent."""
    m = len(want)
    masks = {}
    for j, c in enumerate(want):
        masks[c] = masks.get(c, 0) | (1 << j)
    full, last, d = (1 << m) - 1, 1 << (m - 1), 0
    for h in hay:
        d = (d | ((d << 1) | 1)) & full if h == "\0" else ((d << 1) | 1) & masks.get(h, 0)
        if d & last:
            return True
    return False


class Pty:
    def __init__(self, argv, cwd, env):
        self.master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
        self.child = subprocess.Popen(argv, cwd=cwd, env=env, stdin=slave, stdout=slave, stderr=slave,
                                      close_fds=True, preexec_fn=os.setsid)
        os.close(slave)
        self.raw = b""

    def pump(self, timeout):
        r, _, _ = select.select([self.master], [], [], timeout)
        if not r:
            return
        try:
            data = os.read(self.master, 65536)
        except OSError:
            return
        if b"\x1b[6n" in data:
            os.write(self.master, f"\x1b[{ROWS};1R".encode())
        if b"\x1b[?u" in data or b"\x1b[c" in data:
            os.write(self.master, b"\x1b[?0u\x1b[?1;2c")
        self.raw += data

    def text(self):
        return re.sub(rb"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b[()][0-9A-B]|\x1b[=>78]", b"", self.raw).decode(errors="replace")

    def cells(self):
        """The text with each cell a repaint skipped as NUL: the renderer writes
        only cells that changed and jumps the cursor over the rest, so a needle
        can arrive with a character missing (`c\\x1b[24;25Hmpleted`)."""
        out, row, col = [], None, 0
        for m in re.finditer(rb"\x1b\[(\d*);(\d*)H|\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b[()][0-9A-B]|\x1b[=>78]|[^\x1b]+",
                             self.raw):
            if m.group(1) is not None:
                r, c = int(m.group(1) or 1), int(m.group(2) or 1)
                out.append("\0" * (c - col) if r == row and c > col else "\n")
                row, col = r, c
            elif not m.group(0).startswith(b"\x1b"):
                text = m.group(0).decode(errors="replace")
                out.append(text)
                col = col + len(text) if "\n" not in text and "\r" not in text else 0
                row = row if "\n" not in text and "\r" not in text else None
        return "".join(out)

    def wait_for(self, needle, timeout=15):
        """Repaints move the cursor between words, so whitespace is ignored,
        and a cell a repaint skipped matches any character."""
        want = "".join(needle.split())
        end = time.time() + timeout
        while time.time() < end:
            if skipped_match("".join(self.cells().split()), want):
                return True
            if self.child.poll() is not None:
                break
            self.pump(0.1)
        return False

    def send(self, s):
        os.write(self.master, s.encode() if isinstance(s, str) else s)
        end = time.time() + 0.6
        while time.time() < end:
            self.pump(0.05)

    def submit(self, s):
        """Typed text and Enter apart, so the client does not read a paste."""
        self.send(s)
        self.send("\r")


def main():
    faulthandler.dump_traceback_later(int(os.environ.get("SMOKE_TIMEOUT", "600")), exit=True)
    plasma = os.environ.get("PLASMA_BIN") or os.path.join(REPO, "target/debug/plasma")
    if not os.access(plasma, os.X_OK):
        print(f"build first: cargo build -p plasma-cli -p plasma-tui ({plasma} missing)", file=sys.stderr)
        return 1
    root = tempfile.mkdtemp(prefix="plasma-rust-smoke.")
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Mock)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    port = server.server_address[1]

    env = {k: v for k, v in os.environ.items() if not k.startswith("PLASMA_")}
    env.update(XDG_CONFIG_HOME=f"{root}/config", XDG_DATA_HOME=f"{root}/data", XDG_STATE_HOME=f"{root}/state",
               XDG_CACHE_HOME=f"{root}/cache", TERM="xterm-256color", HOME=root)
    os.makedirs(f"{root}/config/plasma/cells/mock")
    os.makedirs(f"{root}/project")
    os.makedirs(f"{root}/.plasma")
    with open(f"{root}/.plasma/config.toml", "w") as f:
        f.write('model = "mock/mock-model"\n')
    with open(f"{root}/config/plasma/cells/mock/cell.toml", "w") as f:
        f.write(f'kind = "provider"\nwire = "openai-chat"\nbase_url = "http://127.0.0.1:{port}/v1"\n'
                '[[models]]\nid = "mock-model"\n')

    failures = []

    def check(name, ok):
        print(f"{'ok  ' if ok else 'FAIL'} {name}")
        if not ok:
            failures.append(name)

    started = time.time()
    p = Pty([plasma], f"{root}/project", env)
    p.pump(2)
    check("the client starts", p.child.poll() is None)
    reg = f"{root}/data/plasma/server.json"
    end = time.time() + 15
    while not os.path.exists(reg) and time.time() < end:
        p.pump(0.1)
    check("the registration is private", os.path.exists(reg) and (os.stat(reg).st_mode & 0o077) == 0)
    password = json.load(open(reg))["password"] if os.path.exists(reg) else "?"
    ps = subprocess.run(["ps", "-A", "-ww", "-o", "args="], capture_output=True, text=True).stdout
    check("no argv carries the password", password not in ps)

    p.submit("say hi")
    check("a prompt streams an answer", p.wait_for("Hello from mock."))
    first = time.time() - started

    p.submit("make a file")
    check("a write asks for permission", p.wait_for("smoke.txt"))
    p.send("a")
    check("the approved write ran", p.wait_for("File written.") and os.path.exists(f"{root}/project/smoke.txt"))

    def smoke_file():
        try:
            return open(f"{root}/project/smoke.txt").read()
        except OSError:
            return ""

    def wait_file(want, timeout=10):
        end = time.time() + timeout
        while time.time() < end and smoke_file() != want:
            p.pump(0.1)
        return smoke_file() == want

    p.submit("file always")
    p.wait_for("smoke.txt")
    p.send("s")
    check("allow always runs the write", wait_file("always"))
    p.submit("file again")
    check("the grant skips the next question", wait_file("again"))

    p.send("!")
    p.submit("printf 'shell-%s' ok")
    check("a ! command shows its output", p.wait_for("shell-ok"))

    p.submit("/goal make a.txt say hello")
    check("a goal shows its description, not its prompt", p.wait_for("Goal set: make a.txt say hello"))
    check("a goal without the completion line continues", p.wait_for("Goal: continuing (1)"))
    check("a goal ends on the completion line", p.wait_for("Goal completed"))
    p.submit("/goal status")
    check("goal status shows its progress", p.wait_for("Goal completed: make a.txt say hello (1 continuation)"))


    def copies():
        return [base64.b64decode(m).decode(errors="replace") for m in re.findall(rb"\x1b\]52;c;([A-Za-z0-9+/=]*)", p.raw)]

    def mouse(code, col, row, up=False):
        p.send(f"\x1b[<{code};{col};{row}{'m' if up else 'M'}")

    draft = " ".join(["alpha", "beta", "gamma", "delta"] * 6)
    p.send(draft)
    before = len(copies())
    mouse(0, 5, 27)
    mouse(32, 99, 28)
    mouse(0, 99, 28, up=True)
    p.pump(0.5)
    got = copies()[before:]
    check("a drag over a wrapped draft copies exactly the draft", got == [draft])
    check("the copy has no border, marker or cursor", bool(got) and not any(c in got[0] for c in "\u2502\u203a\u258a\u256d\u2570"))
    before = len(copies())
    mouse(0, 1, 27)
    mouse(32, 60, 27)
    mouse(0, 60, 27, up=True)
    mouse(0, 10, 30)
    mouse(32, 40, 30)
    mouse(0, 40, 30, up=True)
    p.pump(0.5)
    check("a drag that starts on the border or the status row copies nothing", len(copies()) == before)
    p.send("\x15")

    p.submit("spawn helper")
    check("a background agent reports back", p.wait_for("Agent \u201chelper job\u201d completed", 30))

    p.submit("hang now")
    check("a hanging stream shows its partial text", p.wait_for("partial answer"))
    p.send("\x03")
    check("ctrl+c interrupts without quitting", p.wait_for("Step interrupted", 5) and p.child.poll() is None)

    p.submit("/exit")
    if p.child.poll() is None:
        p.send("\r")
    end = time.time() + 10
    while time.time() < end and p.child.poll() is None:
        p.pump(0.1)
    check("/exit quits cleanly", p.child.poll() == 0)
    check("the terminal is restored", b"\x1b[?25h" in p.raw[-4096:] or b"\x1b[?1049l" in p.raw[-4096:])
    check("the registration is removed", not os.path.exists(reg))
    left = re.sub(rb"\x1b\[[0-9;?<>]*[ -/]*[@-~]", b"", p.raw.rsplit(b"\x1b[?1049l", 1)[-1]).decode(errors="replace")
    check("a used session leaves exactly its resume command", re.fullmatch(r"plasma -s \S+\r?\n", left) is not None)
    check("the transcript is not replayed into the shell", "Hello from mock." not in left)
    if p.child.poll() is None:
        os.killpg(p.child.pid, signal.SIGTERM)
    q = Pty([plasma], f"{root}/project", env)
    q.pump(2)
    check("an unused session starts", q.child.poll() is None)
    q.submit("/exit")
    if q.child.poll() is None:
        q.send("\r")
    end = time.time() + 10
    while time.time() < end and q.child.poll() is None:
        q.pump(0.1)
    check("an unused session quits cleanly", q.child.poll() == 0)
    unused = re.sub(rb"\x1b\[[0-9;?<>]*[ -/]*[@-~]", b"", q.raw.rsplit(b"\x1b[?1049l", 1)[-1]).decode(errors="replace")
    check("an unused session prints no resume command", unused.strip() == "")
    if q.child.poll() is None:
        os.killpg(q.child.pid, signal.SIGTERM)
    i = Pty([plasma, "--inline"], f"{root}/project", env)
    i.pump(2)
    i.submit("say hi")
    check("an inline prompt streams an answer", i.wait_for("Hello from mock."))
    i.submit("/exit")
    if i.child.poll() is None:
        i.send("\r")
    end = time.time() + 10
    while time.time() < end and i.child.poll() is None:
        i.pump(0.1)
    check("an inline session quits cleanly", i.child.poll() == 0)
    inline_left = re.sub(rb"\x1b\[[0-9;?<>]*[ -/]*[@-~]", b"", i.raw.rsplit(b"\x1b[J", 1)[-1]).decode(errors="replace")
    check("an inline session erases its rows and leaves only the resume command",
          re.fullmatch(r"plasma -s \S+\r?\n", inline_left) is not None)
    if i.child.poll() is None:
        os.killpg(i.child.pid, signal.SIGTERM)
    server.shutdown()
    print(f"first answer after {first:.2f}s; {len(failures)} failure(s)")
    if failures:
        print(p.text()[-3000:])
    if os.environ.get("KEEP") == "1":
        print(f"kept {root}")
    else:
        shutil.rmtree(root, ignore_errors=True)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
