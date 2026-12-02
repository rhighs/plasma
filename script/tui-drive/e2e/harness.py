"""Opaque-box E2E harness wrapping drive.py, tmux, PTYs, ANSI SGR parsing, and geometry helpers."""

from __future__ import annotations

import atexit
import fcntl
import json
import os
import pty
import re
import select
import shlex
import shutil
import subprocess
import sys
import tempfile
import termios
import threading
import time
import unicodedata
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

HERE = Path(__file__).resolve().parent
TUI_DRIVE_DIR = HERE.parent
DRIVE_PY = TUI_DRIVE_DIR / "drive.py"
TMUX = shutil.which("tmux") or "tmux"

ANSI_OSC_RE = re.compile(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)")
ANSI_CSI_RE = re.compile(r"\x1b\[[0-9:;?]*[ -/]*[@-~]")
ANSI_ESC2_RE = re.compile(r"\x1b[@-Z\\-_]")
SGR_SEQ_RE = re.compile(r"\x1b\[([0-9:;]*)m")

BRAILLE_SPINNER = set("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏")
ASCII_SPINNER = set("|/-\\")
HALF_BLOCKS = set("▀▄█")
ORB_BLOCKS = set("▀▄")
MONO_ORB_BLOCKS = set("░▒▓█")
ASCII_ORB_CHARS = set(".:+*#@")

_ACTIVE_LOCK = threading.Lock()
_ACTIVE_SESSIONS: set[DriverSession] = set()


class TestFailure(AssertionError):
    """Assertion failure with rich TUI screen diagnostics."""


@dataclass
class TestCase:
    id: str
    tier: int
    feature: str
    title: str
    fn: Callable[[TestContext], None]


@dataclass
class SgrSpan:
    text: str
    fg: tuple | None = None
    bg: tuple | None = None
    bold: bool = False
    dim: bool = False
    italic: bool = False
    underline: bool = False
    reverse: bool = False


@dataclass
class SgrReport:
    spans: list[SgrSpan] = field(default_factory=list)
    raw_codes: list[str] = field(default_factory=list)
    rgb_fgs: list[tuple[int, int, int]] = field(default_factory=list)
    rgb_bgs: list[tuple[int, int, int]] = field(default_factory=list)
    c256_fgs: list[int] = field(default_factory=list)
    c256_bgs: list[int] = field(default_factory=list)
    c16_fgs: list[int] = field(default_factory=list)
    c16_bgs: list[int] = field(default_factory=list)

    def has_truecolor(self) -> bool:
        return bool(self.rgb_fgs or self.rgb_bgs)

    def has_256(self) -> bool:
        return bool(self.c256_fgs or self.c256_bgs)

    def has_16(self) -> bool:
        return bool(self.c16_fgs or self.c16_bgs)

    def has_any_color(self) -> bool:
        return self.has_truecolor() or self.has_256() or self.has_16()

    def bold_texts(self) -> list[str]:
        return [s.text for s in self.spans if s.bold and s.text]

    def dim_texts(self) -> list[str]:
        return [s.text for s in self.spans if s.dim and s.text]

    def italic_texts(self) -> list[str]:
        return [s.text for s in self.spans if s.italic and s.text]


def strip_ansi(s: str) -> str:
    s = ANSI_OSC_RE.sub("", s)
    s = ANSI_CSI_RE.sub("", s)
    s = ANSI_ESC2_RE.sub("", s)
    return s


def normalize_caret(raw: str) -> str:
    """Normalize blinking composer caret ('█' vs ' ') across Block and ASCII tiers."""
    return re.sub(r"([›>]\s)[█ ]", r"\1_", raw)


def welcome_orb_region(snap: ScreenSnapshot) -> str:
    """Return raw ANSI rows of the welcome orb/wordmark region, excluding composer & status rows."""
    plain = snap.plain_rows()
    cut = len(plain)
    for i, ln in enumerate(plain):
        s = ln.lstrip()
        if s.startswith("╭") or s.startswith("+-") or s.startswith("│ ›") or s.startswith("| >"):
            cut = i
            break
    else:
        cut = max(1, len(plain) - 4)
    return "\n".join(snap.rows[:cut])


def char_width(ch: str) -> int:
    if not ch:
        return 0
    cp = ord(ch)
    if cp < 32 or cp == 0x7F or (0xFE00 <= cp <= 0xFE0F) or cp == 0x200D:
        return 0
    cat = unicodedata.category(ch)
    if cat in ("Mn", "Me", "Cf"):
        return 0
    eaw = unicodedata.east_asian_width(ch)
    return 2 if eaw in ("W", "F") else 1


def display_width(s: str) -> int:
    plain = strip_ansi(s)
    return sum(char_width(ch) for ch in plain)


def first_nonspace_col(s: str) -> int | None:
    plain = strip_ansi(s)
    col = 0
    for ch in plain:
        if ch != " ":
            return col
        col += 1
    return None


def substring_col(line: str, needle: str) -> int | None:
    plain = strip_ansi(line)
    idx = plain.find(needle)
    if idx < 0:
        return None
    return display_width(plain[:idx])


def _parse_sgr_params(param_str: str) -> list[list[int]]:
    """Parse SGR parameter string supporting both `;` and `:` subparameters."""
    if not param_str:
        return [[0]]
    groups: list[list[int]] = []
    for part in param_str.split(";"):
        if ":" in part:
            sub = [int(x) if x else 0 for x in part.split(":")]
            groups.append(sub)
        else:
            groups.append([int(part) if part else 0])
    return groups


def parse_ansi_lines(ansi_text: str) -> list[list[SgrSpan]]:
    """Parse ANSI SGR text into lines of SgrSpan objects."""
    clean = ANSI_OSC_RE.sub("", ansi_text)
    lines: list[list[SgrSpan]] = []
    for raw_line in clean.split("\n"):
        fg: tuple | None = None
        bg: tuple | None = None
        bold = False
        dim = False
        italic = False
        underline = False
        reverse = False
        spans: list[SgrSpan] = []

        pos = 0
        for m in ANSI_CSI_RE.finditer(raw_line):
            if m.start() > pos:
                txt = raw_line[pos : m.start()]
                if txt:
                    spans.append(
                        SgrSpan(
                            text=txt,
                            fg=fg,
                            bg=bg,
                            bold=bold,
                            dim=dim,
                            italic=italic,
                            underline=underline,
                            reverse=reverse,
                        )
                    )
            pos = m.end()
            seq = m.group(0)
            if not seq.endswith("m"):
                continue
            groups = _parse_sgr_params(seq[2:-1])
            i = 0
            while i < len(groups):
                g = groups[i]
                code = g[0]
                if len(g) >= 5 and code in (38, 48) and g[1] == 2:
                    # Colon-separated 38:2:CS:R:G:B or 38:2:R:G:B
                    if len(g) >= 6:
                        rgb = (g[3], g[4], g[5])
                    else:
                        rgb = (g[2], g[3], g[4])
                    if code == 38:
                        fg = ("rgb", *rgb)
                    else:
                        bg = ("rgb", *rgb)
                    i += 1
                    continue
                if len(g) >= 3 and code in (38, 48) and g[1] == 5:
                    idx = g[2]
                    if idx < 16:
                        c16 = (30 + idx if idx < 8 else 90 + idx - 8) if code == 38 else (40 + idx if idx < 8 else 100 + idx - 8)
                        val = ("16", c16)
                    else:
                        val = ("256", idx)
                    if code == 38:
                        fg = val
                    else:
                        bg = val
                    i += 1
                    continue

                if code == 0:
                    fg = bg = None
                    bold = dim = italic = underline = reverse = False
                elif code == 1:
                    bold = True
                elif code == 2:
                    dim = True
                elif code == 3:
                    italic = True
                elif code == 4:
                    underline = True
                elif code == 7:
                    reverse = True
                elif code == 22:
                    bold = dim = False
                elif code == 23:
                    italic = False
                elif code == 24:
                    underline = False
                elif code == 27:
                    reverse = False
                elif code == 39:
                    fg = None
                elif code == 49:
                    bg = None
                elif 30 <= code <= 37 or 90 <= code <= 97:
                    fg = ("16", code)
                elif 40 <= code <= 47 or 100 <= code <= 107:
                    bg = ("16", code)
                elif code in (38, 48) and i + 1 < len(groups):
                    mode = groups[i + 1][0]
                    if mode == 5 and i + 2 < len(groups):
                        idx = groups[i + 2][0]
                        if idx < 16:
                            c16 = (30 + idx if idx < 8 else 90 + idx - 8) if code == 38 else (40 + idx if idx < 8 else 100 + idx - 8)
                            val = ("16", c16)
                        else:
                            val = ("256", idx)
                        if code == 38:
                            fg = val
                        else:
                            bg = val
                        i += 3
                        continue
                    if mode == 2 and i + 4 < len(groups):
                        rgb = (groups[i + 2][0], groups[i + 3][0], groups[i + 4][0])
                        if code == 38:
                            fg = ("rgb", *rgb)
                        else:
                            bg = ("rgb", *rgb)
                        i += 5
                        continue
                i += 1

        if pos < len(raw_line):
            txt = raw_line[pos:]
            if txt:
                spans.append(
                    SgrSpan(
                        text=txt,
                        fg=fg,
                        bg=bg,
                        bold=bold,
                        dim=dim,
                        italic=italic,
                        underline=underline,
                        reverse=reverse,
                    )
                )
        lines.append(spans)
    return lines


def line_sets_bg(raw_line: str) -> bool:
    """True if raw ANSI line sets a non-default background SGR (even on trailing spaces)."""
    clean = ANSI_OSC_RE.sub("", raw_line)
    for m in ANSI_CSI_RE.finditer(clean):
        seq = m.group(0)
        if not seq.endswith("m"):
            continue
        groups = _parse_sgr_params(seq[2:-1])
        i = 0
        while i < len(groups):
            g = groups[i]
            code = g[0]
            if code == 48 and ((len(g) >= 3 and g[1] in (2, 5)) or (i + 1 < len(groups) and groups[i + 1][0] in (2, 5))):
                return True
            if 40 <= code <= 47 or 100 <= code <= 107:
                return True
            i += 1
    return False


def inspect_sgr(ansi_text: str) -> SgrReport:
    report = SgrReport()
    for m in SGR_SEQ_RE.finditer(ansi_text):
        report.raw_codes.append(m.group(1))
    for line_spans in parse_ansi_lines(ansi_text):
        for sp in line_spans:
            report.spans.append(sp)
            if sp.fg:
                kind = sp.fg[0]
                if kind == "rgb":
                    report.rgb_fgs.append(sp.fg[1:])
                elif kind == "256":
                    report.c256_fgs.append(sp.fg[1])
                elif kind == "16":
                    report.c16_fgs.append(sp.fg[1])
            if sp.bg:
                kind = sp.bg[0]
                if kind == "rgb":
                    report.rgb_bgs.append(sp.bg[1:])
                elif kind == "256":
                    report.c256_bgs.append(sp.bg[1])
                elif kind == "16":
                    report.c16_bgs.append(sp.bg[1])
    return report


def srgb_channel(c: int) -> float:
    s = c / 255.0
    return s / 12.92 if s <= 0.04045 else ((s + 0.055) / 1.055) ** 2.4


def rel_luminance(rgb: tuple[int, int, int]) -> float:
    r, g, b = rgb
    return 0.2126 * srgb_channel(r) + 0.7152 * srgb_channel(g) + 0.0722 * srgb_channel(b)


def contrast_ratio(rgb1: tuple[int, int, int], rgb2: tuple[int, int, int]) -> float:
    l1, l2 = rel_luminance(rgb1), rel_luminance(rgb2)
    hi, lo = max(l1, l2), min(l1, l2)
    return (hi + 0.05) / (lo + 0.05)


def classify_plasma_hue(rgb: tuple[int, int, int]) -> str | None:
    """Classify an RGB color into green, purple, orange, or core plasma emission."""
    r, g, b = rgb
    if r >= 200 and g >= 180 and b >= 110 and (r + g) > 2 * b:
        return "core"
    if g > r + 20 and g > b + 5:
        return "green"
    if r > g + 20 and b > g + 20:
        return "purple"
    if r > g + 25 and g >= b and r >= 150:
        return "orange"
    return None


def assert_no_color(ansi_text: str, context: str = "NO_COLOR") -> SgrReport:
    rep = inspect_sgr(ansi_text)
    if rep.has_any_color():
        raise TestFailure(
            f"{context}: expected zero color SGR sequences, found "
            f"rgb_fg={rep.rgb_fgs[:5]} rgb_bg={rep.rgb_bgs[:5]} "
            f"256_fg={rep.c256_fgs[:5]} 16_fg={rep.c16_fgs[:5]}"
        )
    return rep


@dataclass
class ScreenSnapshot:
    raw: str
    header: str
    rows: list[str]
    ansi: bool = False

    @property
    def text(self) -> str:
        return "\n".join(self.rows)

    def plain_rows(self) -> list[str]:
        return [strip_ansi(r) for r in self.rows]

    def plain_text(self) -> str:
        return "\n".join(self.plain_rows())

    def find_rows(self, pattern: str | re.Pattern[str]) -> list[tuple[int, str]]:
        rx = re.compile(pattern) if isinstance(pattern, str) else pattern
        hits = []
        for idx, line in enumerate(self.plain_rows()):
            if rx.search(line):
                hits.append((idx, line))
        return hits

    def find_row(self, pattern: str | re.Pattern[str]) -> tuple[int, str]:
        hits = self.find_rows(pattern)
        if not hits:
            raise TestFailure(
                f"Pattern {pattern!r} not found on screen.\nScreen:\n{self.dump()}"
            )
        return hits[0]

    def dump(self, numbered: bool = True) -> str:
        lines = [self.header] if self.header else []
        for i, r in enumerate(self.plain_rows()):
            lines.append(f"{i:2d}|{r}" if numbered else r)
        return "\n".join(lines)


class DriverSession:
    """Isolated driver wrapping script/tui-drive/drive.py and direct fast tmux capture."""

    def __init__(
        self,
        sid: str,
        drive_dir: Path,
        bin_dir: Path,
    ):
        self.sid = sid
        self.drive_dir = drive_dir
        self.bin_dir = bin_dir
        self.session_dir = drive_dir / sid
        self.work_dir = self.session_dir / "work"
        self.sock = f"plasma-drive-{sid}"
        self.pane = "main:0.0"
        self.started = False
        self._meta_cache: dict | None = None

    def _drive_env(self) -> dict[str, str]:
        env = os.environ.copy()
        env["DRIVE_DIR"] = str(self.drive_dir)
        env["PLASMA_BIN_DIR"] = str(self.bin_dir)
        env["PYTHONDONTWRITEBYTECODE"] = "1"
        return env

    def _run_drive(
        self,
        *args: str,
        timeout: float = 30.0,
        check: bool = True,
    ) -> subprocess.CompletedProcess[str]:
        cmd = [sys.executable, str(DRIVE_PY), "-S", self.sid, *args]
        p = subprocess.run(
            cmd,
            env=self._drive_env(),
            capture_output=True,
            text=True,
            timeout=timeout,
        )
        if check and p.returncode != 0:
            raise TestFailure(
                f"drive.py {' '.join(args)} failed (rc={p.returncode}):\n"
                f"STDOUT:\n{p.stdout}\nSTDERR:\n{p.stderr}"
            )
        return p

    def _meta(self) -> dict:
        meta_file = self.session_dir / "meta.json"
        if meta_file.is_file():
            self._meta_cache = json.loads(meta_file.read_text())
        return self._meta_cache or {"env": {}, "size": [120, 36], "inline": False, "yolo": False}

    def _tmux_env(self) -> dict[str, str]:
        d = self.session_dir
        meta = self._meta()
        e = {
            "PATH": f"/usr/bin:/bin:/usr/sbin:/sbin:{Path(TMUX).parent}",
            "TERM": "xterm-256color",
            "LANG": "en_US.UTF-8",
            "SHELL": "/bin/sh",
            **meta.get("env", {}),
            "HOME": str(d / "home"),
            "XDG_CONFIG_HOME": str(d / "config"),
            "XDG_DATA_HOME": str(d / "data"),
            "XDG_STATE_HOME": str(d / "state"),
            "XDG_CACHE_HOME": str(d / "cache"),
            "XDG_RUNTIME_DIR": str(d / "runtime"),
            "TMPDIR": str(d / "tmp"),
            "PLASMA_DRIVE_DIR": str(d),
        }
        return e

    def tmux(self, *args: str, input_bytes: bytes | None = None, check: bool = True) -> subprocess.CompletedProcess[bytes]:
        kw = {"stdin": subprocess.DEVNULL} if input_bytes is None else {"input": input_bytes}
        p = subprocess.run(
            [TMUX, "-L", self.sock, "-f", "/dev/null", *args],
            capture_output=True,
            env=self._tmux_env(),
            timeout=10,
            **kw,
        )
        if check and p.returncode != 0:
            raise TestFailure(
                f"tmux {' '.join(args)} failed: {p.stderr.decode(errors='replace').strip()}"
            )
        return p

    def start(
        self,
        *,
        size: str = "120x36",
        inline: bool = False,
        yolo: bool = False,
        first_run: bool = False,
        model: str = "replay/alpha",
        env: dict[str, str] | None = None,
        config: str | None = None,
        files: dict[str, str] | None = None,
        git: bool = False,
        git_branch: str | None = None,
        scenario: Path | str | None = None,
        plasma_args: list[str] | None = None,
        timeout: float = 25.0,
    ) -> DriverSession:
        self.drive_dir.mkdir(parents=True, exist_ok=True)
        args = [
            "start",
            "--name",
            self.sid,
            "--size",
            size,
            "--bin-dir",
            str(self.bin_dir),
            "--timeout",
            str(timeout),
            "-q",
        ]
        if inline:
            args.append("--inline")
        # `yolo` is accepted for caller compatibility; Plasma has no permission prompts.
        _ = yolo
        if first_run:
            args.append("--first-run")
        else:
            args.extend(["--model", model])
        if env:
            for k, v in env.items():
                args.extend(["--env", f"{k}={v}"])
        if config:
            args.extend(["--config", config])
        if files:
            for rel, content in files.items():
                encoded = content.replace("\n", "\\n")
                args.extend(["--file", f"{rel}={encoded}"])
        if git or git_branch:
            args.append("--git")
        if git_branch:
            args.extend(["--git-branch", git_branch])
        if scenario:
            args.extend(["--scenario", str(scenario)])
        if plasma_args:
            args.append("--plasma-args")
            args.extend(plasma_args)

        cmd = [sys.executable, str(DRIVE_PY), *args]
        with _ACTIVE_LOCK:
            _ACTIVE_SESSIONS.add(self)
        p = subprocess.run(
            cmd,
            env=self._drive_env(),
            capture_output=True,
            text=True,
            timeout=timeout + 15.0,
        )
        if p.returncode != 0:
            raise TestFailure(
                f"drive.py start failed (rc={p.returncode}):\n"
                f"STDOUT:\n{p.stdout}\nSTDERR:\n{p.stderr}"
            )
        self.started = True
        return self

    def stop(self, keep: bool = False) -> None:
        with _ACTIVE_LOCK:
            _ACTIVE_SESSIONS.discard(self)
        if not self.session_dir.exists() and not self.started:
            return
        args = ["stop"]
        if keep:
            args.append("--keep")
        try:
            p = self._run_drive(*args, timeout=20.0, check=False)
            if p.returncode != 0:
                subprocess.run(
                    [sys.executable, str(DRIVE_PY), "stop", "--all"] + (["--keep"] if keep else []),
                    env=self._drive_env(),
                    capture_output=True,
                    text=True,
                    timeout=20.0,
                )
        finally:
            self.started = False

    def keys(self, *tokens: str, text: bool = False, settle: bool = True) -> None:
        if settle:
            args = ["keys", "-q"]
            if text:
                args.append("--text")
            args.extend(tokens)
            self._run_drive(*args)
            return

        # Fast non-settling key dispatch (mirrors drive.py send_tokens)
        key_rx = re.compile(
            r"(?:[CMS]-)*(?:Enter|Escape|Tab|BTab|Space|BSpace|DC|IC|Up|Down|Left|Right|Home|End"
            r"|PageUp|PageDown|F\d\d?|\S)"
        )
        mods = {"ctrl": "C-", "alt": "M-", "shift": "S-"}
        for tok in tokens:
            if tok.startswith("hex:") and not text:
                hex_bytes = re.findall(r"[0-9a-fA-F]{2}", tok[4:])
                self.tmux("send-keys", "-t", self.pane, "-H", *hex_bytes)
            else:
                mapped = re.sub(r"(ctrl|alt|shift)\+", lambda m: mods[m.group(1).lower()], tok, flags=re.I)
                key = mapped if (not text and len(mapped) > 1 and key_rx.fullmatch(mapped)) else None
                if key:
                    self.tmux("send-keys", "-t", self.pane, key)
                    if key == "Escape":
                        time.sleep(0.15)
                elif tok:
                    if tok.endswith(";") or "\n" in tok:
                        self.tmux("load-buffer", "-b", "drv", "-", input_bytes=tok.encode())
                        self.tmux("paste-buffer", "-r", "-d", "-b", "drv", "-t", self.pane)
                    else:
                        self.tmux("send-keys", "-t", self.pane, "-l", "--", tok)
            time.sleep(0.02)

    def type(self, text: str, settle: bool = True) -> None:
        if settle:
            self._run_drive("type", "-q", text)
            return
        if text.endswith(";") or "\n" in text:
            self.tmux("load-buffer", "-b", "drv", "-", input_bytes=text.encode())
            self.tmux("paste-buffer", "-r", "-d", "-b", "drv", "-t", self.pane)
        else:
            self.tmux("send-keys", "-t", self.pane, "-l", "--", text)

    def submit(self, text: str, settle: bool = True) -> None:
        if settle:
            self._run_drive("submit", "-q", text)
            return
        self.type(text, settle=False)
        self.tmux("send-keys", "-t", self.pane, "Enter")

    def paste(self, text: str) -> None:
        # Use literal newline replacement carefully via temporary file to avoid escaping bugs
        pfile = self.session_dir / "tmp/paste_payload.txt"
        pfile.parent.mkdir(parents=True, exist_ok=True)
        pfile.write_text(text, encoding="utf-8")
        self._run_drive("paste", "-q", "--file", str(pfile))

    def wait_for(
        self,
        regex: str,
        *,
        timeout: float = 15.0,
        gone: bool = False,
        history: bool = False,
        ignore_case: bool = False,
    ) -> str:
        args = ["wait-for", regex, "--timeout", str(timeout)]
        if gone:
            args.append("--gone")
        if history:
            args.append("--history")
        if ignore_case:
            args.append("-i")
        p = self._run_drive(*args, timeout=timeout + 5.0, check=False)
        if p.returncode != 0:
            raise TestFailure(
                f"wait_for({regex!r}, gone={gone}, history={history}) failed (rc={p.returncode}):\n"
                f"STDERR:\n{p.stderr}\nSTDOUT:\n{p.stdout}"
            )
        return p.stdout

    def resize(self, size: str, settle: bool = True) -> None:
        if settle:
            self._run_drive("resize", "-q", size)
            return
        w, h = (int(x) for x in size.lower().split("x"))
        self.tmux("resize-window", "-t", "main:0", "-x", str(w), "-y", str(h))
        meta_file = self.session_dir / "meta.json"
        if meta_file.is_file():
            m = json.loads(meta_file.read_text())
            m["size"] = [w, h]
            meta_file.write_text(json.dumps(m))

    def mouse(
        self,
        action: str,
        col: int,
        row: int,
        *,
        to_col: int = 0,
        to_row: int = 0,
        n: int = 3,
        settle: bool = True,
    ) -> None:
        if settle:
            args = ["mouse", "-q", action, str(col), str(row)]
            if action == "drag":
                args.extend(["--to-col", str(to_col), "--to-row", str(to_row)])
            if action in ("wheel-up", "wheel-down"):
                args.extend(["-N", str(n)])
            self._run_drive(*args)
            return
        x, y, tx, ty = col + 1, row + 1, to_col + 1, to_row + 1
        seqs = {
            "click": [f"\x1b[<0;{x};{y}M", f"\x1b[<0;{x};{y}m"],
            "wheel-up": [f"\x1b[<64;{x};{y}M"] * n,
            "wheel-down": [f"\x1b[<65;{x};{y}M"] * n,
            "drag": [f"\x1b[<0;{x};{y}M", f"\x1b[<32;{tx};{ty}M", f"\x1b[<0;{tx};{ty}m"],
        }
        for q in seqs[action]:
            self.tmux("send-keys", "-t", self.pane, "-H", *[f"{b:02x}" for b in q.encode()])
            time.sleep(0.01)

    def provider(
        self,
        action: str,
        arg: str | None = None,
        *,
        sticky: bool = False,
        retry_after: int | None = None,
        delay_ms: int | None = None,
    ) -> str:
        args = ["provider", action]
        if arg is not None:
            args.append(arg)
        if sticky:
            args.append("--sticky")
        if retry_after is not None:
            args.extend(["--retry-after", str(retry_after)])
        if delay_ms is not None:
            args.extend(["--delay-ms", str(delay_ms)])
        return self._run_drive(*args).stdout

    def provider_log(self, tail: int = 0, all_hits: bool = False) -> str:
        args = ["provider-log"]
        if tail:
            args.extend(["--tail", str(tail)])
        if all_hits:
            args.append("--all")
        return self._run_drive(*args).stdout

    def tui(
        self,
        action: str,
        *,
        signal_name: str = "KILL",
        cont: bool = False,
        resume: str | None = None,
        inline: bool | None = None,
    ) -> str:
        args = ["tui", action, "-q"]
        if action == "kill":
            args.extend(["--signal", signal_name])
        if action == "relaunch":
            if cont:
                args.append("--continue")
            if resume:
                args.extend(["--resume", resume])
            if inline is True:
                args.append("--inline")
            elif inline is False:
                args.append("--no-inline")
        return self._run_drive(*args).stdout

    def screen(
        self,
        *,
        ansi: bool = False,
        scrollback: bool = False,
        full: bool = True,
        numbers: bool = False,
    ) -> ScreenSnapshot:
        args = ["screen"]
        if ansi:
            args.append("--ansi")
        if scrollback:
            args.append("--scrollback")
        if full:
            args.append("--full")
        if numbers:
            args.append("-n")
        p = self._run_drive(*args)
        raw = p.stdout
        lines = raw.rstrip("\n").split("\n")
        header = lines[0] if lines else ""
        body = lines[1:] if len(lines) > 1 else []
        if numbers:
            stripped = []
            for ln in body:
                m = re.match(r"^\s*\d+[> ]\|(.*)$", ln)
                stripped.append(m.group(1) if m else ln)
            body = stripped
        return ScreenSnapshot(raw=raw, header=header, rows=body, ansi=ansi)

    def grab_fast(self, *, ansi: bool = False, scrollback: bool = False) -> ScreenSnapshot:
        args = ["capture-pane", "-p", "-t", self.pane]
        if ansi:
            args.append("-e")
        if scrollback:
            args.extend(["-S", "-"])
        p = self.tmux(*args, check=False)
        raw = p.stdout.decode("utf-8", "replace")
        rows = [r.rstrip() for r in raw.rstrip("\n").split("\n")]
        return ScreenSnapshot(raw=raw, header=f"-- {self.sid} fast --", rows=rows, ansi=ansi)

    def pane_info(self) -> dict[str, int | bool | str]:
        fmt = (
            "#{pane_width}|#{pane_height}|#{cursor_x}|#{cursor_y}|"
            "#{alternate_on}|#{history_size}|#{pane_dead}|#{pane_dead_status}|"
            "#{pane_pid}|#{mouse_any_flag}|#{mouse_standard_flag}|#{mouse_sgr_flag}"
        )
        p = self.tmux("display-message", "-p", "-t", self.pane, fmt, check=False)
        parts = p.stdout.decode("utf-8", "replace").strip().split("|")
        if p.returncode != 0 or len(parts) < 12:
            raise TestFailure(f"pane_info failed: {parts!r}")
        return {
            "w": int(parts[0]),
            "h": int(parts[1]),
            "cx": int(parts[2]),
            "cy": int(parts[3]),
            "alt": parts[4] == "1",
            "hist": int(parts[5]),
            "dead": parts[6] == "1",
            "status": parts[7],
            "pid": int(parts[8] or 0),
            "mouse_any": parts[9] == "1",
            "mouse_std": parts[10] == "1",
            "mouse_sgr": parts[11] == "1",
        }

    def sample_frames(
        self,
        count: int = 5,
        interval_s: float = 0.12,
        *,
        ansi: bool = True,
        scrollback: bool = False,
    ) -> list[ScreenSnapshot]:
        frames: list[ScreenSnapshot] = []
        for i in range(count):
            if i > 0:
                time.sleep(interval_s)
            frames.append(self.grab_fast(ansi=ansi, scrollback=scrollback))
        return frames

    def logs(self, tail: int = 40) -> str:
        p = self._run_drive("logs", "--tail", str(tail), check=False)
        return p.stdout + p.stderr


def run_pty_dumb(
    bin_dir: Path,
    scratch_root: Path,
    *,
    env_extra: dict[str, str] | None = None,
    timeout: float = 10.0,
) -> tuple[int, bytes]:
    """Launch plasma directly in an isolated PTY with TERM=dumb to test refusal."""
    tmp_home = Path(tempfile.mkdtemp(prefix="dumb-pty-", dir=str(scratch_root)))
    try:
        for sub in ("home/.plasma", "config/plasma", "data", "state", "cache", "runtime", "tmp", "work"):
            (tmp_home / sub).mkdir(parents=True, exist_ok=True)
        os.chmod(tmp_home / "runtime", 0o700)
        env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "TERM": "dumb",
            "LANG": "en_US.UTF-8",
            "SHELL": "/bin/sh",
            "HOME": str(tmp_home / "home"),
            "XDG_CONFIG_HOME": str(tmp_home / "config"),
            "XDG_DATA_HOME": str(tmp_home / "data"),
            "XDG_STATE_HOME": str(tmp_home / "state"),
            "XDG_CACHE_HOME": str(tmp_home / "cache"),
            "XDG_RUNTIME_DIR": str(tmp_home / "runtime"),
            "TMPDIR": str(tmp_home / "tmp"),
        }
        if env_extra:
            env.update(env_extra)

        master_fd, slave_fd = pty.openpty()

        def _preexec():
            os.setsid()
            fcntl.ioctl(slave_fd, termios.TIOCSCTTY, 0)

        proc = subprocess.Popen(
            [str(bin_dir / "plasma")],
            stdin=slave_fd,
            stdout=slave_fd,
            stderr=slave_fd,
            cwd=str(tmp_home / "work"),
            env=env,
            preexec_fn=_preexec,
            close_fds=True,
        )
        os.close(slave_fd)

        chunks: list[bytes] = []
        deadline = time.monotonic() + timeout
        try:
            while time.monotonic() < deadline:
                r, _, _ = select.select([master_fd], [], [], 0.1)
                if r:
                    try:
                        data = os.read(master_fd, 4096)
                    except OSError:
                        break
                    if not data:
                        break
                    chunks.append(data)
                elif proc.poll() is not None:
                    # Drain any remaining bytes
                    while True:
                        r2, _, _ = select.select([master_fd], [], [], 0.02)
                        if not r2:
                            break
                        try:
                            data = os.read(master_fd, 4096)
                        except OSError:
                            data = b""
                        if not data:
                            break
                        chunks.append(data)
                    break
            else:
                proc.kill()
                raise TestFailure("TERM=dumb PTY launch timed out without exiting")
        finally:
            try:
                os.close(master_fd)
            except OSError:
                pass
        rc = proc.wait(timeout=2.0)
        return rc, b"".join(chunks)
    finally:
        shutil.rmtree(tmp_home, ignore_errors=True)


class TestContext:
    """Per-test isolated resources and cleanup tracker."""

    def __init__(self, test_id: str, drive_dir: Path, bin_dir: Path, keep_on_fail: bool = False):
        self.test_id = test_id
        self.drive_dir = drive_dir
        self.bin_dir = bin_dir
        self.keep_on_fail = keep_on_fail
        self.sessions: list[DriverSession] = []
        self._cleanups: list[Callable[[], None]] = []
        self._seq = 0
        self.failed = False

    def new_session(self, tag: str = "") -> DriverSession:
        self._seq += 1
        safe = re.sub(r"[^A-Za-z0-9_-]", "", self.test_id.lower())[:14]
        suffix = f"_{tag}" if tag else ""
        sid = f"{safe}_{self._seq}{suffix}_{os.getpid() % 10000}"[:38]
        sess = DriverSession(sid=sid, drive_dir=self.drive_dir, bin_dir=self.bin_dir)
        self.sessions.append(sess)
        return sess

    def add_cleanup(self, fn: Callable[[], None]) -> None:
        self._cleanups.append(fn)

    def cleanup(self) -> None:
        keep = self.failed and self.keep_on_fail
        for fn in reversed(self._cleanups):
            try:
                fn()
            except Exception:
                pass
        for s in reversed(self.sessions):
            try:
                s.stop(keep=keep)
            except Exception:
                pass
        if not keep and self.drive_dir.exists():
            shutil.rmtree(self.drive_dir, ignore_errors=True)


def cleanup_all_active_sessions() -> None:
    with _ACTIVE_LOCK:
        sessions = list(_ACTIVE_SESSIONS)
    for s in sessions:
        try:
            s.stop(keep=False)
        except Exception:
            pass


atexit.register(cleanup_all_active_sessions)
