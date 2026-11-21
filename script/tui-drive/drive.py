#!/usr/bin/env python3
import argparse
import base64
import json
import os
import pwd
import re
import shlex
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import tomllib
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
BASE = Path(os.environ.get("DRIVE_DIR") or Path(tempfile.gettempdir()) / "plasma-tui-drive")
BIN = Path(os.environ.get("PLASMA_BIN_DIR") or HERE.parents[1] / "target/debug")
TMUX = shutil.which("tmux")
MARK = "PLASMA_DRIVE_DIR"
OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))
KEY = re.compile(r"(?:[CMS]-)*(?:Enter|Escape|Tab|BTab|Space|BSpace|DC|IC|Up|Down|Left|Right|Home|End"
                 r"|PageUp|PageDown|F\d\d?|\S)")
MODS = {"ctrl": "C-", "alt": "M-", "shift": "S-"}


def die(msg):
    print(f"drive: {msg}", file=sys.stderr)
    sys.exit(1)


def check_isolated(d):
    d = d.resolve()
    env = os.environ
    home = Path(pwd.getpwuid(os.getuid()).pw_dir).resolve()
    real = [home / ".plasma", Path(env.get("XDG_CONFIG_HOME") or home / ".config") / "plasma",
            Path(env.get("XDG_DATA_HOME") or home / ".local/share") / "plasma",
            Path(env.get("XDG_STATE_HOME") or home / ".local/state") / "plasma"]
    real = [r.resolve() for r in real]
    if d == home or d in home.parents or any(d == r or d in r.parents or r in d.parents for r in real):
        die(f"{d} overlaps your real home or plasma directories; set DRIVE_DIR elsewhere")


class Sess:
    def __init__(self, sid, meta=None):
        if not re.fullmatch(r"[A-Za-z0-9_-]{1,40}", sid):
            die(f"bad session id {sid!r}")
        self.id = sid
        self.dir = BASE / sid
        check_isolated(self.dir)
        if meta is None:
            f = self.dir / "meta.json"
            if not f.exists():
                die(f"no such session {sid!r}; try `drive.py list`")
            meta = json.loads(f.read_text())
        self.meta = meta
        self.sock = f"plasma-drive-{sid}"
        self.pane = "main:0.0"
        self.work = self.dir / "work"
        self.bin = Path(meta["bin"])

    def save(self):
        (self.dir / "meta.json").write_text(json.dumps(self.meta))

    def env(self, extra=None):
        d = self.dir
        e = {"PATH": f"/usr/bin:/bin:/usr/sbin:/sbin:{Path(TMUX).parent}", "TERM": "xterm-256color",
             "LANG": "en_US.UTF-8", "SHELL": "/bin/sh", **self.meta["env"], **(extra or {}),
             "HOME": str(d / "home"), "XDG_CONFIG_HOME": str(d / "config"), "XDG_DATA_HOME": str(d / "data"),
             "XDG_STATE_HOME": str(d / "state"), "XDG_CACHE_HOME": str(d / "cache"),
             "XDG_RUNTIME_DIR": str(d / "runtime"), "TMPDIR": str(d / "tmp"), MARK: str(d)}
        port = self.provider_port()
        if port:
            for k in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"):
                e[k] = f"http://127.0.0.1:{port}"
            e["NO_PROXY"] = e["no_proxy"] = "127.0.0.1,localhost,::1"
        return e

    def tmux(self, *args, input=None, check=True):
        kw = {"stdin": subprocess.DEVNULL} if input is None else {"input": input}
        p = subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", *args], capture_output=True,
                           env=self.env(), timeout=10, **kw)
        if check and p.returncode:
            raise RuntimeError(f"tmux {args[0]} failed: {p.stderr.decode(errors='replace').strip()}")
        return p

    def provider_port(self):
        try:
            return int((self.dir / "provider/provider.port").read_text())
        except (OSError, ValueError):
            return None

    def ctl(self, method, path, body=None):
        port = self.provider_port()
        if not port:
            raise RuntimeError("provider not running")
        data = None if body is None else json.dumps(body).encode()
        with OPENER.open(urllib.request.Request(f"http://127.0.0.1:{port}{path}", data=data, method=method),
                         timeout=3) as r:
            return json.loads(r.read())

    def reg(self):
        try:
            return tomllib.loads((self.dir / "data/plasma/server.toml").read_text())
        except (OSError, tomllib.TOMLDecodeError):
            return None

    def api(self, path, method="GET", body=None):
        reg = self.reg()
        if not reg:
            raise RuntimeError("no server registered (server.toml missing)")
        tok = base64.b64encode(f"plasma:{reg['password']}".encode()).decode()
        hdr = {"Authorization": "Basic " + tok, "Content-Type": "application/json"}
        data = None if body is None else json.dumps(body).encode()
        with OPENER.open(urllib.request.Request(reg["url"].rstrip("/") + path, data=data, headers=hdr,
                                                method=method), timeout=5) as r:
            raw = r.read()
            return json.loads(raw) if raw else None

    def server_pid(self):
        reg = self.reg()
        pid = reg and reg.get("pid")
        if not isinstance(pid, int) or not alive(pid):
            return None
        cmd = ps_cmd(pid)
        return pid if reg.get("exe") == str(self.bin / "plasma") and " serve" in cmd else None


def sessions():
    return sorted(p.parent.name for p in BASE.glob("*/meta.json"))


def pick(a):
    sid = a.session or a.gsession or os.environ.get("DRIVE_SESSION")
    if sid:
        return Sess(sid)
    ss = sessions()
    if len(ss) == 1:
        return Sess(ss[0])
    die("no sessions; run `drive.py start`" if not ss else "several sessions; pass -S <id>: " + ", ".join(ss))


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def ps_cmd(pid):
    return subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()


def children(pid):
    out = subprocess.run(["ps", "-axo", "pid=,ppid=,command="], capture_output=True, text=True).stdout
    rows = (ln.split(None, 2) for ln in out.splitlines())
    return [(int(r[0]), r[2]) for r in rows if len(r) == 3 and r[1] == str(pid)]


def marked(d):
    flag = "-axwwE" if sys.platform == "darwin" else "axwwe"
    out = subprocess.run(["ps", flag, "-o", "pid=,command="], capture_output=True, text=True).stdout
    needle = f"{MARK}={d} "
    pids = (int(ln.split(None, 1)[0]) for ln in out.splitlines() if needle in ln + " ")
    return [p for p in pids if p != os.getpid()]


def reap(d):
    t0 = time.time()
    termed = set()
    while pids := marked(d):
        late = time.time() - t0 > 8
        for p in pids:
            if late or p not in termed:
                termed.add(p)
                try:
                    os.kill(p, signal.SIGKILL if late else signal.SIGTERM)
                except ProcessLookupError:
                    pass
        if time.time() - t0 > 12:
            return pids
        time.sleep(0.2)
    return []


def pane_info(s):
    fmt = "#{pane_width}|#{pane_height}|#{cursor_x}|#{cursor_y}|#{alternate_on}|#{history_size}|" \
          "#{pane_dead}|#{pane_dead_status}|#{pane_pid}"
    p = s.tmux("display-message", "-p", "-t", s.pane, fmt, check=False)
    f = p.stdout.decode().strip().split("|")
    if p.returncode or len(f) < 9:
        return None
    return {"w": f[0], "h": f[1], "cx": int(f[2]), "cy": int(f[3]), "alt": f[4] == "1", "hist": int(f[5]),
            "dead": f[6] == "1", "status": f[7], "pid": int(f[8] or 0)}


def grab(s, ansi=False, scrollback=False):
    args = ["capture-pane", "-p", "-t", s.pane] + (["-e"] if ansi else []) + (["-S", "-"] if scrollback else [])
    return s.tmux(*args, check=False).stdout.decode("utf-8", "replace")


def show(s, a=None, ansi=False, scrollback=False):
    info = pane_info(s)
    if not info:
        die("tmux pane gone (session stopped?)")
    numbers, full = getattr(a, "numbers", False), getattr(a, "full", False)
    flags = ["alt" if info["alt"] else "inline", f"cursor={info['cx']},{info['cy']}"]
    if info["hist"]:
        flags.append(f"scrollback={info['hist']}")
    if info["dead"]:
        flags.append(f"PANE-EXITED({info['status']})")
    print(f"-- {s.id} {info['w']}x{info['h']} {' '.join(flags)} --")
    blank = 0
    for i, r in enumerate(grab(s, ansi, scrollback or info["dead"]).rstrip("\n").split("\n")):
        r = r.rstrip()
        if not r and not full:
            blank += 1
            continue
        if blank:
            print(f"   ({blank} blank row{'s' * (blank > 1)})")
            blank = 0
        print(f"{i:2d}{'>' if i == info['cy'] else ' '}|{r}" if numbers else r)
    if blank:
        print(f"   ({blank} blank row{'s' * (blank > 1)})")


def settle(s, quiet=0.15, cap=1.5):
    last, t_last, t0 = None, time.time(), time.time()
    while time.time() - t0 < cap:
        cur = grab(s)
        if cur != last:
            last, t_last = cur, time.time()
        elif time.time() - t_last >= quiet:
            return
        time.sleep(0.04)


def as_key(tok):
    tok = re.sub(r"(ctrl|alt|shift)\+", lambda m: MODS[m.group(1).lower()], tok, flags=re.I)
    return tok if len(tok) > 1 and KEY.fullmatch(tok) else None


def send_text(s, text):
    # tmux reads a trailing ";" as a command separator, so those go through a paste buffer
    if text.endswith(";") or "\n" in text:
        s.tmux("load-buffer", "-b", "drv", "-", input=text.encode())
        s.tmux("paste-buffer", "-r", "-d", "-b", "drv", "-t", s.pane)
    else:
        s.tmux("send-keys", "-t", s.pane, "-l", "--", text)


def send_tokens(s, toks, literal=False):
    for tok in toks:
        if tok.startswith("hex:") and not literal:
            s.tmux("send-keys", "-t", s.pane, "-H", *re.findall(r"[0-9a-fA-F]{2}", tok[4:]))
        elif key := None if literal else as_key(tok):
            s.tmux("send-keys", "-t", s.pane, key)
            if key == "Escape":
                time.sleep(0.15)
        elif tok:
            send_text(s, tok)
        time.sleep(0.02)


def tui_cmd(s, inline, flags):
    args = (["--inline"] if inline else []) + (["--yolo"] if s.meta["yolo"] else []) + flags
    return "exec " + shlex.join([str(s.bin / "plasma"), *args])


def start_tui(s, flags, respawn=False):
    cmd = tui_cmd(s, s.meta["inline"], flags)
    if respawn:
        s.tmux("respawn-pane", "-k", "-t", s.pane, "-c", str(s.work), cmd)
        return
    w, h = s.meta["size"]
    s.tmux("start-server", ";", "set-option", "-s", "exit-empty", "off", ";",
           "set-option", "-g", "history-limit", "100000", ";", "set-option", "-g", "status", "off", ";",
           "set-option", "-g", "remain-on-exit", "on", ";", "set-option", "-g", "default-shell", "/bin/sh", ";",
           "set-option", "-g", "default-terminal", "xterm-256color", ";",
           "new-session", "-d", "-s", "main", "-x", str(w), "-y", str(h), "-c", str(s.work), cmd)


def first_paint(s, timeout):
    t0 = time.time()
    while time.time() - t0 < timeout:
        info = pane_info(s)
        if (info and info["dead"]) or grab(s).strip():
            break
        time.sleep(0.05)
    return int((time.time() - t0) * 1000)


def cmd_start(a):
    bin_dir = Path(a.bin_dir).resolve()
    for exe in ("plasma", "plasma-tui"):
        if not (bin_dir / exe).is_file():
            die(f"{bin_dir / exe} missing; run `cargo build -p plasma-cli -p plasma-tui` or pass --bin-dir")
    env = dict(kv.split("=", 1) for kv in a.env)
    if bad := [k for k in env if k == MARK or k == "HOME" or k.startswith("XDG_")]:
        die(f"--env {bad[0]} would break isolation")
    w, h = (int(x) for x in a.size.lower().split("x"))
    s = Sess(a.name or "e" + os.urandom(2).hex(), {"size": [w, h], "inline": a.inline, "yolo": a.yolo,
                                                  "env": env, "bin": str(bin_dir)})
    if s.dir.exists():
        die(f"session {s.id} exists")
    for sub in ("home/.plasma", "config/plasma/cells", "data", "state", "cache", "runtime", "tmp", "work", "provider"):
        (s.dir / sub).mkdir(parents=True)
    os.chmod(s.dir / "runtime", 0o700)
    s.save()
    try:
        launch(s, a)
    except BaseException:
        stop(s)
        raise


def launch(s, a):
    log = open(s.dir / "provider/stderr", "wb")
    cmd = [sys.executable, str(HERE / "replay.py"), "--dir", str(s.dir / "provider")]
    subprocess.Popen(cmd + (["--scenario", a.scenario] if a.scenario else []), stdout=log, stderr=log,
                     stdin=subprocess.DEVNULL, env=s.env(), start_new_session=True)
    for _ in range(100):
        if s.provider_port():
            break
        time.sleep(0.05)
    else:
        die("provider did not start; see provider/stderr")
    cfg = "[web.search]\nprovider = 'none'\n"
    if not a.first_run:
        cfg = f"model = '{a.model}'\n" + cfg
        (s.dir / "config/plasma/cells/replay").mkdir()
        (s.dir / "config/plasma/cells/replay/cell.toml").write_text(
            "kind = 'provider'\nwire = 'openai-chat'\ndiscovery = 'none'\n"
            f"base_url = 'http://127.0.0.1:{s.provider_port()}/replay/v1'\n")
    (s.dir / "home/.plasma/config.toml").write_text(cfg + (a.config or "") + "\n")
    (s.dir / "home/.gitconfig").write_text("[user]\n\tname = Driver\n\temail = driver@example.invalid\n"
                                           "[init]\n\tdefaultBranch = main\n")
    for spec in a.file:
        p, _, content = spec.partition("=")
        f = s.work / p
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_text(content.replace("\\n", "\n"))
    if a.git:
        for c in ("init -q", "add -A", "commit -qm init --allow-empty"):
            subprocess.run(["git", *c.split()], cwd=s.work, env=s.env(), capture_output=True)
    start_tui(s, a.plasma_args)
    ms = first_paint(s, a.timeout)
    print(f"session {s.id}  (export DRIVE_SESSION={s.id})\ndir {s.dir}\nwork {s.work}\nfirst paint after {ms}ms")
    time.sleep(0.4)
    show(s)


def cmd_keys(a):
    s = pick(a)
    send_tokens(s, a.tokens, a.text)
    settle(s)
    if not a.quiet:
        show(s, a)


def cmd_type(a):
    s = pick(a)
    send_text(s, " ".join(a.text))
    if a.enter:
        s.tmux("send-keys", "-t", s.pane, "Enter")
    settle(s)
    if not a.quiet:
        show(s, a)


def cmd_paste(a):
    s = pick(a)
    data = Path(a.file).read_bytes() if a.file else " ".join(a.text).replace("\\n", "\n").encode()
    s.tmux("load-buffer", "-b", "drvp", "-", input=data)
    s.tmux("paste-buffer", "-p", "-r", "-d", "-b", "drvp", "-t", s.pane)
    settle(s)
    if not a.quiet:
        show(s, a)


def cmd_screen(a):
    show(pick(a), a, a.ansi, a.scrollback)


def cmd_wait_for(a):
    s = pick(a)
    rx = re.compile(a.regex, re.M | (re.I if a.i else 0))
    t0 = time.time()
    while True:
        hit = rx.search(grab(s, scrollback=a.history))
        if bool(hit) != a.gone:
            print(f"wait-for /{a.regex}/ {'gone' if a.gone else repr(hit.group(0)[:80])} "
                  f"after {int((time.time() - t0) * 1000)}ms")
            if a.show:
                show(s, a)
            return
        info = pane_info(s)
        if time.time() - t0 > a.timeout or (info and info["dead"] and not a.gone):
            print(f"TIMEOUT /{a.regex}/ after {int((time.time() - t0) * 1000)}ms; screen was:", file=sys.stderr)
            show(s, a)
            sys.exit(2)
        time.sleep(0.03)


def cmd_wait_idle(a):
    s = pick(a)
    t0 = time.time()
    idle, act = 0, None
    while time.time() - t0 < a.timeout:
        try:
            act = s.api("/api/session/active")["data"]
        except (RuntimeError, OSError, KeyError) as e:
            act = f"api error: {e}"
        idle = 0 if act else idle + 1
        if idle >= 3:
            print(f"idle after {int((time.time() - t0) * 1000)}ms")
            if a.show:
                show(s, a)
            return
        time.sleep(0.1)
    print(f"TIMEOUT: still active: {act}", file=sys.stderr)
    show(s, a)
    sys.exit(2)


def cmd_resize(a):
    s = pick(a)
    w, h = (int(x) for x in a.size.lower().split("x"))
    s.tmux("resize-window", "-t", "main:0", "-x", str(w), "-y", str(h))
    s.meta["size"] = [w, h]
    s.save()
    settle(s)
    if not a.quiet:
        show(s, a)


def cmd_mouse(a):
    s = pick(a)
    x, y, tx, ty = a.col + 1, a.row + 1, a.to_col + 1, a.to_row + 1
    seqs = {"click": [f"\x1b[<0;{x};{y}M", f"\x1b[<0;{x};{y}m"],
            "wheel-up": [f"\x1b[<64;{x};{y}M"] * a.n, "wheel-down": [f"\x1b[<65;{x};{y}M"] * a.n,
            "drag": [f"\x1b[<0;{x};{y}M", f"\x1b[<32;{tx};{ty}M", f"\x1b[<0;{tx};{ty}m"]}
    for q in seqs[a.action]:
        s.tmux("send-keys", "-t", s.pane, "-H", *[f"{b:02x}" for b in q.encode()])
        time.sleep(0.01)
    settle(s)
    if not a.quiet:
        show(s, a)


def cmd_provider(a):
    s = pick(a)
    gate = a.arg or "default"
    if a.action == "release":
        s.ctl("POST", "/_ctl/release", {"gate": gate, "sticky": a.sticky})
        print("released", gate, "(sticky)" if a.sticky else "")
    elif a.action == "hold":
        s.ctl("POST", "/_ctl/hold", {"gate": gate})
        print("re-armed", gate)
    elif a.action == "state":
        print(json.dumps(s.ctl("GET", "/_ctl/state"), indent=1))
    elif a.action == "fail-next":
        status, _, n = (a.arg or "429").partition(":")
        s.ctl("POST", "/_ctl/fail_next", {"status": int(status), "n": int(n or 1), "retry_after": a.retry_after})
        print(f"next {n or 1} model request(s) fail with HTTP {status}")
    elif a.action == "models":
        ids = a.arg.split(",") if a.arg else []
        s.ctl("POST", "/_ctl/models", {"models": ids, "delay_ms": a.delay_ms} if ids else {"delay_ms": a.delay_ms})
        print("models", ids or "(unchanged)", "delay", a.delay_ms)
    elif a.action == "reload":
        s.ctl("POST", "/_ctl/reload")
        print("scenario reloaded")
    elif a.action == "body":
        print((s.dir / "provider/bodies" / f"{int(a.arg):04d}.json").read_text())


def cmd_provider_log(a):
    s = pick(a)
    try:
        recs = s.ctl("GET", "/_ctl/log?since=0")["recs"]
    except (RuntimeError, OSError):
        recs = [json.loads(x) for x in (s.dir / "provider/provider.jsonl").read_text().splitlines()]
    model = [r for r in recs if r["kind"] == "model"]
    other = [r for r in recs if r["kind"] != "model"]
    egress = sorted({r["path"] for r in other if r["kind"] == "egress"})
    if egress:
        print("EGRESS ATTEMPTS (blocked): " + ", ".join(egress))
    if a.all:
        model = recs
    elif other:
        hits = {}
        for r in other:
            if r["kind"] != "egress":
                hits[r["path"]] = hits.get(r["path"], 0) + 1
        if hits:
            print("non-model hits: " + ", ".join(f"{p} x{n}" for p, n in sorted(hits.items())) + " (--all lists them)")
    print(f"{'#':>3} {'t+s':>7} {'model':8} {'msg':>3} {'tl':>3} {'KB':>6} {'k':>2}  {'prompt/directive':40} outcome")
    for r in model[-a.tail:] if a.tail else model:
        t = r["t"] / 1000
        if r["kind"] != "model":
            print(f"{r['id']:3d} {t:7.2f} {r['kind']} {r['path']}")
            continue
        sent = r.get("sent") or {}
        extra = f"txt={sent.get('text', 0)}c" + (f" tools={','.join(sent['tools'])}" if sent.get("tools") else "")
        out = f"{r.get('outcome') or 'RUNNING'} {r.get('dur_ms', '')}ms {extra}" + (" CHILD" if r["child"] else "")
        print(f"{r['id']:3d} {t:7.2f} {r['model'][:8]:8} {r['nmsg']:3d} {r['ntools']:3d} {r['bytes'] / 1024:6.1f} "
              f"{r['k']:2d}  {(r['directive'] or r['last_user'])[:40]:40} {out}")


def serve_up(s, wait):
    end = time.time() + wait
    while time.time() < end:
        if pid := s.server_pid():
            return pid
        time.sleep(0.1)
    log = open(s.dir / "serve.log", "ab")
    subprocess.Popen([str(s.bin / "plasma"), "serve", "--port", "0"] + (["--yolo"] if s.meta["yolo"] else []),
                     cwd=s.work, env=s.env(), stdin=subprocess.DEVNULL, stdout=log, stderr=log,
                     start_new_session=True)
    end = time.time() + 15
    while time.time() < end:
        if pid := s.server_pid():
            return pid
        time.sleep(0.05)
    die("server did not register in 15s; see serve.log")


def cmd_server(a):
    s = pick(a)
    if a.action in ("stop", "restart"):
        p = subprocess.run([str(s.bin / "plasma"), "stop"], env=s.env(), capture_output=True, text=True,
                           cwd=s.work, timeout=30)
        print((p.stdout + p.stderr).strip() or "plasma stop: ok")
    if a.action == "kill":
        pid = s.server_pid() or die("no owned server running")
        os.kill(pid, signal.SIGKILL)
        print(f"SIGKILL {pid}")
    if a.action in ("start", "restart"):
        print(f"server up pid={serve_up(s, 3 if a.action == 'restart' else 0)}")


def tui_pid(s, info):
    pids = [p for p, c in children(info["pid"]) if "plasma-tui" in c] if info else []
    return pids[0] if pids else die("no plasma-tui child of the pane process found")


def cmd_tui(a):
    s = pick(a)
    info = pane_info(s) or die("tmux pane gone (session stopped?)")
    if a.action == "kill":
        pid = tui_pid(s, info)
        os.kill(pid, getattr(signal, "SIG" + a.signal))
        print(f"sent {a.signal} to plasma-tui pid {pid}")
    elif a.action == "close-terminal":
        os.kill(info["pid"], signal.SIGHUP)
        print(f"SIGHUP to pane process {info['pid']}")
    else:
        if a.inline is not None:
            s.meta["inline"] = a.inline
            s.save()
        start_tui(s, (["--continue"] if a.cont else []) + (["--session", a.resume] if a.resume else []), True)
        print(f"relaunched; first paint after {first_paint(s, 20)}ms")
    time.sleep(0.6)
    show(s, a)


def cmd_plasma(a):
    s = pick(a)
    p = subprocess.run([str(s.bin / "plasma"), *a.args], env=s.env({"NO_COLOR": "1"}), cwd=s.work,
                       capture_output=True, text=True, timeout=a.timeout)
    sys.stdout.write(p.stdout)
    sys.stderr.write(p.stderr)
    sys.exit(p.returncode)


def cmd_api(a):
    s = pick(a)
    print(json.dumps(s.api(a.path, a.method, json.loads(a.body) if a.body else None), indent=1)[:a.max])


def cmd_events(a):
    s = pick(a)
    con = sqlite3.connect(f"file:{s.dir / 'data/plasma/kernel.db'}?mode=ro", uri=True, timeout=2)
    rx = re.compile(a.type or "")
    rows = [r for r in con.execute("SELECT stream_seq, aggregate_id, type, data FROM events ORDER BY stream_seq")
            if rx.search(r[2])]
    for seq, agg, typ, data in rows[-a.tail:]:
        flat = re.sub(r"\s+", " ", data)[:140]
        print(f"{seq:5d} {agg[-8:]:8s} {typ:28s} {flat}")


def cmd_logs(a):
    s = pick(a)
    f = s.dir / "data/plasma/log" / f"{a.which}.log"
    if not f.exists():
        die(f"{f} missing")
    print("\n".join(f.read_text(errors="replace").splitlines()[-a.tail:]))


def cmd_list(a):
    for sid in sessions():
        s = Sess(sid)
        print(f"{sid}  server pid={s.server_pid()}  dir={s.dir}")


def stop(s, keep=False):
    sock = s.tmux("display-message", "-p", "#{socket_path}", check=False).stdout.decode().strip()
    s.tmux("kill-server", check=False)
    left = reap(s.dir)
    if sock:
        Path(sock).unlink(missing_ok=True)
    if left:
        print(f"WARN processes still alive: {left}", file=sys.stderr)
    if not keep:
        shutil.rmtree(s.dir, ignore_errors=True)
    return not left


def cmd_stop(a):
    if not a.all and not (a.session or a.gsession or os.environ.get("DRIVE_SESSION")):
        die("stop needs -S <id> or $DRIVE_SESSION; --all stops every session")
    ok = True
    for sid in sessions() if a.all else [pick(a).id]:
        s = Sess(sid)
        done = stop(s, a.keep)
        ok = ok and done
        print(f"stopped {sid}" + (f" (kept {s.dir})" if a.keep else ""))
    sys.exit(0 if ok else 1)


def main():
    ap = argparse.ArgumentParser(prog="drive.py", description="Drive the real Plasma TUI in an isolated tmux session")
    ap.add_argument("-S", dest="gsession", help="session id (may also follow the subcommand)")
    com = argparse.ArgumentParser(add_help=False)
    com.add_argument("-S", "--session", help="session id (or $DRIVE_SESSION)")
    com.add_argument("-q", "--quiet", action="store_true", help="do not print the screen afterwards")
    com.add_argument("-n", "--numbers", action="store_true", help="number screen rows, mark the cursor row")
    com.add_argument("--full", action="store_true", help="do not collapse blank rows")
    sub = ap.add_subparsers(dest="cmd", required=True)

    def add(name, fn, help, **defaults):
        p = sub.add_parser(name, parents=[com], help=help)
        p.set_defaults(fn=fn, **defaults)
        return p

    p = add("start", cmd_start, "create an isolated session and launch the real TUI")
    p.add_argument("--name", help="session id (default random)")
    p.add_argument("--size", default="120x36", help="COLSxROWS")
    p.add_argument("--inline", action="store_true", help="launch with --inline")
    p.add_argument("--yolo", action="store_true")
    p.add_argument("--first-run", action="store_true", help="no model configured and no replay cell")
    p.add_argument("--model", default="replay/alpha")
    p.add_argument("--bin-dir", default=str(BIN), help="dir with plasma and plasma-tui (default: target/debug)")
    p.add_argument("--env", action="append", default=[], help="K=V for plasma and the TUI, e.g. NO_COLOR=1")
    p.add_argument("--config", help="extra TOML appended to ~/.plasma/config.toml")
    p.add_argument("--file", action="append", default=[], help="PATH=CONTENT created in the work dir")
    p.add_argument("--git", action="store_true", help="git init and commit the work dir")
    p.add_argument("--scenario", help="python file defining plan(req), see replay.py")
    p.add_argument("--plasma-args", nargs="*", default=[], help="extra args for `plasma`")
    p.add_argument("--timeout", type=float, default=25, help="seconds to wait for the first paint")

    p = add("keys", cmd_keys, "send keys (Enter C-c Escape ctrl+t alt+Enter PageUp hex:1b5b41) or literal text")
    p.add_argument("tokens", nargs="+")
    p.add_argument("--text", action="store_true", help="treat every token as literal text")
    add("type", cmd_type, "type literal text", enter=False).add_argument("text", nargs="+")
    add("submit", cmd_type, "type literal text then Enter", enter=True).add_argument("text", nargs="+")
    p = add("paste", cmd_paste, "bracketed paste; \\n becomes a newline")
    p.add_argument("text", nargs="*")
    p.add_argument("--file")
    p = add("screen", cmd_screen, "print the pane as a text grid with a mode header")
    p.add_argument("--ansi", action="store_true", help="include SGR escapes")
    p.add_argument("--scrollback", action="store_true", help="include scrollback (inline mode output)")

    p = add("wait-for", cmd_wait_for, "wait until REGEX is on screen (exit 2 and a screen dump on timeout)")
    p.add_argument("regex")
    p.add_argument("--timeout", type=float, default=15)
    p.add_argument("--gone", action="store_true", help="wait for it to disappear")
    p.add_argument("--history", action="store_true", help="search scrollback too")
    p.add_argument("-i", action="store_true", help="case-insensitive")
    p.add_argument("--show", action="store_true", help="print the screen on success")
    p = add("wait-idle", cmd_wait_idle, "wait until the server reports no active turn")
    p.add_argument("--timeout", type=float, default=60)
    p.add_argument("--show", action="store_true")
    add("resize", cmd_resize, "resize the terminal (SIGWINCH)").add_argument("size")
    p = add("mouse", cmd_mouse, "send SGR mouse events (fullscreen)")
    p.add_argument("action", choices=["click", "drag", "wheel-up", "wheel-down"])
    p.add_argument("col", type=int, help="0-based column")
    p.add_argument("row", type=int, help="0-based row")
    p.add_argument("--to-col", type=int, default=0)
    p.add_argument("--to-row", type=int, default=0)
    p.add_argument("-N", dest="n", type=int, default=3, help="wheel notches")

    p = add("provider", cmd_provider, "control the replay provider")
    p.add_argument("action", choices=["release", "hold", "fail-next", "models", "body", "state", "reload"])
    p.add_argument("arg", nargs="?", help="gate | STATUS[:n] | a,b | request number")
    p.add_argument("--sticky", action="store_true")
    p.add_argument("--retry-after", type=int)
    p.add_argument("--delay-ms", type=int, default=0)
    p = add("provider-log", cmd_provider_log, "every model request the TUI caused, plus blocked egress")
    p.add_argument("--tail", type=int, default=0)
    p.add_argument("--all", action="store_true", help="include catalog GETs and unexpected routes")

    p = add("server", cmd_server, "the session's own server: stop | start | restart | kill (SIGKILL)")
    p.add_argument("action", choices=["stop", "start", "restart", "kill"])
    p = add("tui", cmd_tui, "TUI process: kill | close-terminal | relaunch")
    p.add_argument("action", choices=["kill", "close-terminal", "relaunch"])
    p.add_argument("--signal", default="KILL", choices=["TERM", "KILL", "HUP", "INT"])
    p.add_argument("--continue", dest="cont", action="store_true")
    p.add_argument("--resume", metavar="SESSION_ID")
    p.add_argument("--inline", action=argparse.BooleanOptionalAction, default=None)

    p = add("plasma", cmd_plasma, "run `plasma ARGS` in the isolated env (doctor, sessions, trace last)")
    p.add_argument("args", nargs=argparse.REMAINDER)
    p.add_argument("--timeout", type=float, default=30)
    p = add("api", cmd_api, "call the session server's HTTP API, e.g. api /api/session")
    p.add_argument("path")
    p.add_argument("--method", default="GET")
    p.add_argument("--body")
    p.add_argument("--max", type=int, default=6000)
    p = add("events", cmd_events, "durable event log (kernel.db)")
    p.add_argument("--type", help="regex on event type")
    p.add_argument("--tail", type=int, default=40)
    p = add("logs", cmd_logs, "tui.log or server.log of the session")
    p.add_argument("which", choices=["tui", "server"])
    p.add_argument("--tail", type=int, default=40)
    add("list", cmd_list, "list sessions")
    p = add("stop", cmd_stop, "kill everything the session started and delete its dir")
    p.add_argument("--keep", action="store_true", help="keep logs, db and provider log for post-mortem")
    p.add_argument("--all", action="store_true")

    a = ap.parse_args()
    if not TMUX:
        die("tmux not found")
    try:
        a.fn(a)
    except subprocess.TimeoutExpired as e:
        die(f"timeout: {e}")
    except (RuntimeError, OSError, sqlite3.Error) as e:
        die(str(e))


if __name__ == "__main__":
    main()
