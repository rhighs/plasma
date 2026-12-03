#!/usr/bin/env python3
import argparse
import hashlib
import importlib.util
import json
import re
import select
import shlex
import socket
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

T0 = time.time()

MODELS = [
    {"id": "alpha", "context_window": 200000},
    {"id": "bravo", "context_window": 200000},
    {"id": "reasoner", "context_window": 100000},
]

def text(s, chunk=48, delay=0.0):
    return ("text", s, chunk, delay)

def reasoning(s, chunk=40, delay=0.0):
    return ("reasoning", s, chunk, delay)

def tool(name, args, cid=None):
    return ("tool", name, args, cid)

def sleep(sec):
    return ("sleep", float(sec))

def hold(gate="default", timeout=600.0):
    return ("hold", gate, float(timeout))

def http_error(status, message="error", retry_after=None, etype=None):
    return ("http_error", int(status), message, retry_after, etype)

def stream_error(message, etype="overloaded_error", code=None):
    return ("stream_error", message, etype, code)

def stall(sec):
    return ("stall", float(sec))

def cut():
    return ("cut",)

def raw(line):
    return ("raw", line)

def usage(inp, out):
    return ("usage", int(inp), int(out))

def finish(reason):
    return ("finish", reason)

class ClientGone(Exception):
    pass

def content_text(c):
    if isinstance(c, str):
        return c
    if isinstance(c, list):
        return "".join(p.get("text", "") for p in c if isinstance(p, dict))
    return ""

def split_directives(line):
    out, cur, q = [], "", None
    for i, c in enumerate(line):
        if q:
            q = None if c == q else q
        elif c in "\"'":
            q = c
        elif c.isspace() and re.match(r"\s+::[a-z]+\b", line[i:]) and cur.lstrip().startswith("::"):
            out.append(cur)
            cur = ""
        cur += c
    out.append(cur)
    return out

class Req:
    def __init__(self, body, n, st):
        self.body = body
        self.n = n
        self.st = st
        self.model = body.get("model", "")
        self.messages = body.get("messages", [])
        self.tools = [t.get("function", {}).get("name", "") for t in body.get("tools") or []]
        users = [i for i, m in enumerate(self.messages) if m.get("role") == "user"]
        self.last_user_idx = users[-1] if users else -1
        self.last_user = content_text(self.messages[users[-1]].get("content")) if users else ""
        tail = self.messages[self.last_user_idx + 1:] if users else []
        self.k = sum(1 for m in tail if m.get("role") == "assistant")
        self.tool_results = [content_text(m.get("content")) for m in tail if m.get("role") == "tool"]
        self.is_child = "agent" not in self.tools
        first = split_directives(self.last_user.strip().splitlines()[0])[-1] if self.last_user.strip() else ""
        m = re.match(r"^\s*::(\w+)\s*(.*)$", first)
        self.directive = m.group(1) if m else None
        self.dargs = m.group(2) if m else ""
        self.dline = first
        self.system = next((content_text(m.get("content")) for m in self.messages if m.get("role") == "system"), "")

    def words(self):
        try:
            return shlex.split(self.dargs)
        except ValueError:
            return self.dargs.split()

    def attempt(self):
        key = hashlib.sha1(f"{self.dline}|{self.k}|{self.last_user_idx}".encode()).hexdigest()
        with self.st.lock:
            self.st.attempts[key] = self.st.attempts.get(key, 0) + 1
            return self.st.attempts[key]

def clip(s, n=160):
    s = " ".join(str(s).split())
    return s if len(s) <= n else s[: n - 1] + "…"

LONG_BLOCKS = [
    "## Section {i}\n\nThis paragraph is generated line {i} of the replay answer. It is long enough to wrap in a narrow terminal so that wrapping, scrollback and reflow can be inspected by eye.\n",
    "- bullet {i}a: `inline code` and **bold text** and a [link](https://example.invalid/{i})\n- bullet {i}b: 日本語のテキスト and emoji 🚀✨ mixed with ascii\n",
    "```rust\nfn line_{i}(x: u32) -> u32 {{\n    x.wrapping_mul({i}).wrapping_add(1)\n}}\n```\n",
    "| col a | col b | col c |\n|---|---|---|\n| {i} | row {i} | 値 {i} |\n",
]

def long_text(n):
    out = [f"LINE {i:04d}\n\n" + LONG_BLOCKS[i % len(LONG_BLOCKS)].format(i=i) for i in range(n)]
    return "\n".join(out) + f"\nEND-OF-LONG {n}\n"

UNICODE_TEXT = (
    "Wide: 日本語 中文 한국어 | Emoji: 🚀 🎉 👩‍💻 🇯🇵 👨‍👩‍👧 | Combining: é ñ å | "
    "RTL: שלום עולם مرحبا | Zero-width: a​b | Box: ┌─┬─┐ │x│y│ └─┴─┘\n"
    "Ruler:  0123456789012345678901234567890123456789\n"
    "Wide:   日本語日本語日本語日本語日本語日本語日本語日本語\n"
    "Emoji:  🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀\n"
)

ERR_MSGS = {"429": "Rate limit exceeded", "500": "Internal error", "503": "Service unavailable",
            "529": "Overloaded", "400": "Bad request: unsupported parameter", "401": "Invalid API key",
            "403": "Forbidden", "404": "model not found"}

def default_plan(r):
    d = r.directive
    w = r.words() if d else []
    m = r.model
    pre = []
    if m == "reasoner" and not (d in ("err", "stall", "cut", "hold") and r.k == 0):
        pre = [reasoning("Thinking about it. First consider the request; then answer carefully. " * 2)]
    after = r.tool_results[-1] if r.tool_results else ""

    if d is None:
        if r.tool_results and r.k:
            return pre + [text(f"continued after tools: {clip(after)}")]
        return pre + [text(f"ok#{r.n} [{m}] {clip(r.last_user, 200)}")]

    if d == "say":
        return pre + [text(r.dargs or "ok")]
    if d == "slow":
        n = int(w[0]) if w else 60
        ms = int(w[1]) if len(w) > 1 else 80
        body = " ".join(f"w{i}" for i in range(n))
        return pre + [text("slow answer: " + body, chunk=12, delay=ms / 1000)]
    if d == "long":
        n = int(w[0]) if w else 120
        ms = int(w[1]) if len(w) > 1 else 0
        return pre + [text(long_text(n), chunk=200, delay=ms / 1000)]
    if d == "big":
        kb = int(w[0]) if w else 50
        return pre + [text(("x" * 99 + "\n") * (kb * 10), chunk=1000)]
    if d == "unicode":
        return pre + [text(UNICODE_TEXT)]
    if d == "reason":
        return [reasoning(r.dargs or "deliberating step by step " * 6, chunk=20, delay=0.05), text("reasoned answer")]
    if d == "hold":
        gate = w[0] if w else "default"
        if r.k == 0:
            return pre + [text("holding partial answer...", chunk=8, delay=0.03), hold(gate), text(" released tail.")]
        return pre + [text(f"after hold: {clip(after)}")]
    if d == "err":
        kind = w[0] if w else "429"
        times = 1
        retry_after = None
        for x in w[1:]:
            if x.startswith("times="):
                times = int(x[6:])
            elif x.isdigit():
                retry_after = int(x)
        if kind == "stream":
            if r.attempt() <= times:
                return [text("partial before stream error "), stream_error("Overloaded")]
            return [text("recovered after stream error")]
        if r.attempt() <= times:
            return [http_error(int(kind), ERR_MSGS.get(kind, "error"), retry_after,
                               "rate_limit_error" if kind == "429" else None)]
        return [text(f"recovered after {times} failure(s)")]
    if d == "stall":
        sec = float(w[0]) if w else 30
        if r.attempt() == 1:
            return [text("about to stall "), stall(sec), text("stall over")]
        return [text("stall over")]
    if d == "silent":
        return [stall(float(w[0]) if w else 30)]
    if d == "cut":
        if r.attempt() == 1:
            return [text("partial then cut "), cut()]
        return [text("recovered after cut")]
    if d == "badjson":
        return [raw("{not json"), text("after bad json")]
    if d == "empty":
        return [finish("stop")]
    if d == "length":
        if r.attempt() == 1:
            return [text("cut by output limit ", chunk=200), finish("length")]
        return [text("continued after length")]
    if d == "usage":
        return [text("big usage reply"), usage(int(w[0]) if w else 150000, 50)]

    if d in ("shell", "bg"):
        if r.k == 0:
            args = {"command": r.dargs}
            if d == "bg":
                args["run_in_background"] = True
            return pre + [text("Running it. "), tool("shell", args)]
        return pre + [text(f"{d} finished: {clip(after)}")]
    if d == "write":
        path, _, content = r.dargs.partition(" ")
        if r.k == 0:
            return pre + [tool("write", {"path": path, "content": content.replace("\\n", "\n") or "hello\n"})]
        return pre + [text(f"write finished: {clip(after)}")]
    if d == "read":
        if r.k == 0:
            return pre + [tool("read", {"path": r.dargs})]
        return pre + [text(f"read finished: {clip(after)}")]
    if d == "edit":
        parts = r.words()
        if r.k == 0:
            return pre + [tool("read", {"path": parts[0]})]
        if r.k == 1:
            return pre + [tool("edit", {"path": parts[0], "old": parts[1], "new": parts[2]})]
        return pre + [text(f"edit finished: {clip(after)}")]
    if d == "reads":
        n = int(w[0]) if w else 5
        if r.k == 0:
            return pre + [tool("read", {"path": f"f{i}.txt"}) for i in range(n)]
        return pre + [text(f"{len(r.tool_results)} reads done")]
    if d == "tool":
        name, _, js = r.dargs.partition(" ")
        if r.k == 0:
            return pre + [tool(name, json.loads(js or "{}"))]
        return pre + [text(f"{name} finished: {clip(after)}")]
    if d == "ask":
        if r.k == 0:
            qs = [{"question": "Which color?", "options": ["amber", "teal", "violet"]},
                  {"question": "What label?"}]
            if r.dargs.strip().startswith("["):
                qs = json.loads(r.dargs)
            return pre + [tool("question", {"questions": qs})]
        return pre + [text(f"answers: {clip(after)}")]
    if d == "spawn":
        n = int(w[0]) if w else 3
        child = w[w.index("--child") + 1] if "--child" in w else "::child {i}"
        if r.k == 0:
            calls = []
            for i in range(n):
                a = {"description": f"child {i}", "prompt": child.replace("{i}", str(i))}
                if "--bg" in w:
                    a["run_in_background"] = True
                calls.append(tool("agent", a))
            return pre + [text(f"Spawning {n} subagents. "), *calls]
        return pre + [text(f"spawned {n}; results: " + " | ".join(clip(t, 40) for t in r.tool_results))]
    if d == "child":
        i = w[0] if w else "0"
        secs = 0.0
        for x in w[1:]:
            if x.startswith("delay="):
                secs = float(x[6:])
        return [text(f"child {i} working. "), sleep(secs), text(f"child {i} done")]
    if d == "plan":
        steps = json.loads(r.dargs)
        if r.k < len(steps):
            return [dict_op(s) for s in steps[r.k]]
        return [text("plan finished")]
    return [text(f"unknown directive ::{d}")]

def dict_op(s):
    k = s["op"]
    if k == "text":
        return text(s["text"], s.get("chunk", 48), s.get("delay", 0))
    if k == "tool":
        return tool(s["name"], s.get("args", {}))
    if k == "sleep":
        return sleep(s["sec"])
    if k == "hold":
        return hold(s.get("gate", "default"))
    if k == "error":
        return http_error(s["status"], s.get("message", "error"), s.get("retry_after"))
    raise ValueError(k)

class State:
    def __init__(self, d, scenario):
        self.dir = d
        self.lock = threading.RLock()
        self.cond = threading.Condition(self.lock)
        self.gen = {}
        self.sticky = set()
        self.attempts = {}
        self.recs = []
        self.n = 0
        self.scenario_path = scenario
        self.scenario = None
        self.models = list(MODELS)
        self.models_delay = 0.0
        self.fail_next = []
        self.waiting = {}
        self.load()
        (d / "bodies").mkdir(exist_ok=True)
        self.out = (d / "provider.jsonl").open("a")

    def load(self):
        if not self.scenario_path:
            return
        spec = importlib.util.spec_from_file_location("scenario", self.scenario_path)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        mod.ops = sys.modules[__name__]
        self.scenario = mod

    def release(self, gate, sticky):
        with self.cond:
            self.gen[gate] = self.gen.get(gate, 0) + 1
            if sticky:
                self.sticky.add(gate)
            self.cond.notify_all()

    def snap(self):
        with self.lock:
            return [dict(x) for x in self.recs]

def ms():
    return int((time.time() - T0) * 1000)

class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, *a):
        pass

    @property
    def st(self):
        return self.server.st

    def reply(self, status, obj, headers=()):
        data = json.dumps(obj).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        for k, v in headers:
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(data)

    def read_body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(n) if n else b""

    def do_CONNECT(self):
        self.note("egress", "CONNECT " + self.path)
        self.send_error(403, "replay: egress blocked")

    def egress(self):
        self.note("egress", f"{self.command} {self.path}")
        self.read_body()
        self.send_error(403, "replay: egress blocked")

    do_PUT = do_DELETE = do_HEAD = do_PATCH = egress

    def do_GET(self):
        if self.path.startswith("http"):
            return self.egress()
        u = urlsplit(self.path)
        if u.path.startswith("/_ctl/"):
            return self.ctl_get(u)
        if u.path == "/replay/v1/models":
            time.sleep(self.st.models_delay)
            self.note("models", u.path)
            return self.reply(200, {"data": self.st.models})
        self.note("unexpected-get", u.path)
        self.reply(404, {"error": {"message": "replay: no such route " + u.path}})

    def do_POST(self):
        if self.path.startswith("http"):
            return self.egress()
        u = urlsplit(self.path)
        if u.path.startswith("/_ctl/"):
            return self.ctl_post(u)
        raw_body = self.read_body()
        if u.path != "/replay/v1/chat/completions":
            self.note("unexpected-post", u.path, bytes=len(raw_body))
            return self.reply(404, {"error": {"message": "replay: no such route " + u.path}})
        try:
            body = json.loads(raw_body)
        except ValueError:
            return self.reply(400, {"error": {"message": "bad json"}})
        self.model_call(body, len(raw_body))

    def note(self, kind, path, **kw):
        with self.st.lock:
            self.st.n += 1
            rec = {"id": self.st.n, "kind": kind, "path": path, "t": ms(), **kw}
            self.st.recs.append(rec)
            self.st.out.write(json.dumps(rec) + "\n")
            self.st.out.flush()

    def ctl_get(self, u):
        if u.path == "/_ctl/log":
            since = int(parse_qs(u.query).get("since", ["0"])[0])
            return self.reply(200, {"recs": [r for r in self.st.snap() if r["id"] > since]})
        if u.path == "/_ctl/state":
            with self.st.lock:
                return self.reply(200, {"recs": len(self.st.recs), "waiting": dict(self.st.waiting),
                                        "sticky": sorted(self.st.sticky), "fail_next": self.st.fail_next,
                                        "models": [m["id"] for m in self.st.models]})
        self.reply(404, {})

    def ctl_post(self, u):
        j = json.loads(self.read_body() or b"{}")
        st = self.st
        if u.path == "/_ctl/release":
            st.release(j.get("gate", "default"), j.get("sticky", False))
        elif u.path == "/_ctl/hold":
            with st.cond:
                st.sticky.discard(j.get("gate", "default"))
        elif u.path == "/_ctl/models":
            with st.lock:
                if "models" in j:
                    st.models = [{"id": m, "context_window": 200000} for m in j["models"]]
                if "delay_ms" in j:
                    st.models_delay = j["delay_ms"] / 1000
        elif u.path == "/_ctl/reload":
            st.load()
        elif u.path == "/_ctl/fail_next":
            with st.lock:
                st.fail_next.append({"status": j.get("status", 429), "n": j.get("n", 1),
                                     "retry_after": j.get("retry_after")})
        elif u.path == "/_ctl/shutdown":
            self.reply(200, {"ok": True})
            threading.Thread(target=self.server.shutdown, daemon=True).start()
            return
        self.reply(200, {"ok": True})

    def gone(self):
        try:
            r, _, _ = select.select([self.connection], [], [], 0)
            return bool(r) and self.connection.recv(1, socket.MSG_PEEK) == b""
        except OSError:
            return True

    def watch_sleep(self, sec):
        end = time.time() + sec
        while time.time() < end:
            if self.gone():
                raise ClientGone()
            time.sleep(min(0.05, max(0, end - time.time())))

    def watch_hold(self, gate, timeout):
        st = self.st
        end = time.time() + timeout
        with st.cond:
            if gate in st.sticky:
                return
            g0 = st.gen.get(gate, 0)
            st.waiting[gate] = st.waiting.get(gate, 0) + 1
        try:
            while time.time() < end:
                with st.cond:
                    if st.gen.get(gate, 0) != g0 or gate in st.sticky:
                        return
                    st.cond.wait(0.05)
                if self.gone():
                    raise ClientGone()
        finally:
            with st.cond:
                st.waiting[gate] -= 1
                if not st.waiting[gate]:
                    del st.waiting[gate]

    def model_call(self, body, nbytes):
        st = self.st
        with st.lock:
            st.n += 1
            n = st.n
        req = Req(body, n, st)
        rec = {"id": n, "kind": "model", "path": "chat/completions", "t": ms(), "model": req.model,
               "nmsg": len(req.messages), "ntools": len(req.tools), "bytes": nbytes, "sys_chars": len(req.system),
               "last_user": clip(req.last_user, 200), "k": req.k, "child": req.is_child,
               "directive": req.dline[:80] if req.directive else None, "outcome": None}
        with st.lock:
            st.recs.append(rec)
        (st.dir / "bodies" / f"{n:04d}.json").write_text(json.dumps(body, indent=1))
        t1 = time.time()
        sent = {"text": 0, "tools": [], "reasoning": 0}
        try:
            fail = None
            with st.lock:
                if st.fail_next:
                    fail = st.fail_next[0]
                    fail["n"] -= 1
                    if fail["n"] <= 0:
                        st.fail_next.pop(0)
            if fail:
                ops = [http_error(fail["status"], "injected failure", fail.get("retry_after"))]
            else:
                ops = st.scenario.plan(req) if st.scenario and hasattr(st.scenario, "plan") else None
                if ops is None:
                    ops = default_plan(req)
            rec["plan"] = [o[0] if o[0] != "tool" else f"tool:{o[1]}" for o in ops]
            outcome = self.run_ops(ops, rec, sent)
        except (ClientGone, BrokenPipeError, ConnectionResetError):
            outcome = "client_closed"
        except Exception as e:
            outcome = f"replay_error: {e!r}"
            try:
                self.reply(500, {"error": {"message": outcome}})
            except OSError:
                pass
        with st.lock:
            rec["outcome"] = outcome
            rec["dur_ms"] = int((time.time() - t1) * 1000)
            rec["sent"] = sent
            st.out.write(json.dumps(rec) + "\n")
            st.out.flush()
        self.close_connection = True

    def run_ops(self, ops, rec, sent):
        started = False
        idx = 0
        cid = 0
        usage_sent = False
        fin = None

        def head():
            nonlocal started
            if not started:
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Cache-Control", "no-cache")
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.flush()
                started = True

        def emit(obj):
            head()
            self.wfile.write(f"data: {obj if isinstance(obj, str) else json.dumps(obj)}\n\n".encode())
            self.wfile.flush()

        def chunks(s, n):
            n = max(1, n)
            return [s[i:i + n] for i in range(0, len(s), n)] or [""]

        def delta(d):
            emit({"choices": [{"index": 0, "delta": d}]})

        for op in ops:
            k = op[0]
            if k == "fixture":
                head()
                self.wfile.write(op[1].read_bytes())
                self.wfile.flush()
                return "complete"
            if k in ("text", "reasoning"):
                key = "content" if k == "text" else "reasoning_content"
                for c in chunks(op[1], op[2]):
                    delta({key: c})
                    sent[k] += len(c)
                    if op[3]:
                        self.watch_sleep(op[3])
            elif k == "tool":
                cid += 1
                call_id = op[3] or f"call_{rec['id']}_{cid}"
                args = op[2] if isinstance(op[2], str) else json.dumps(op[2])
                delta({"tool_calls": [{"index": idx, "id": call_id, "type": "function",
                                       "function": {"name": op[1], "arguments": ""}}]})
                half = max(1, len(args) // 2)
                for part in (args[:half], args[half:]):
                    if part:
                        delta({"tool_calls": [{"index": idx, "function": {"arguments": part}}]})
                idx += 1
                sent["tools"].append(op[1])
            elif k in ("sleep", "stall"):
                head()
                self.watch_sleep(op[1])
            elif k == "hold":
                head()
                self.watch_hold(op[1], op[2])
            elif k == "http_error":
                if started:
                    raise RuntimeError("http_error after the stream started")
                hdrs = [("Retry-After", str(op[3]))] if op[3] is not None else []
                err = {"message": op[2]}
                if op[4]:
                    err["type"] = op[4]
                self.reply(op[1], {"error": err}, hdrs)
                return f"http {op[1]}"
            elif k == "stream_error":
                e = {"message": op[1], "type": op[2]}
                if op[3]:
                    e["code"] = op[3]
                emit({"error": e})
                return "stream_error"
            elif k == "cut":
                head()
                self.connection.shutdown(socket.SHUT_RDWR)
                return "cut"
            elif k == "raw":
                emit(op[1])
            elif k == "usage":
                emit({"choices": [], "usage": {"prompt_tokens": op[1], "completion_tokens": op[2]}})
                usage_sent = True
            elif k == "finish":
                fin = op[1]
        fin = fin or ("tool_calls" if sent["tools"] else "stop")
        emit({"choices": [{"index": 0, "delta": {}, "finish_reason": fin}]})
        if not usage_sent:
            emit({"choices": [], "usage": {"prompt_tokens": 100 + rec["bytes"] // 4,
                                           "completion_tokens": max(3, sent["text"] // 4)}})
        emit("[DONE]")
        return "complete"

class Srv(ThreadingHTTPServer):
    daemon_threads = True
    block_on_close = False
    allow_reuse_address = True

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", required=True)
    ap.add_argument("--scenario")
    a = ap.parse_args()
    d = Path(a.dir)
    srv = Srv(("127.0.0.1", 0), H)
    srv.st = State(d, a.scenario)
    (d / "provider.port").write_text(str(srv.server_port))
    try:
        srv.serve_forever()
    finally:
        srv.server_close()

if __name__ == "__main__":
    main()
