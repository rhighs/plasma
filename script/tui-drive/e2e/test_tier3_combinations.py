"""Tier 3 Cross-Feature Combination tests (10 cases: T3-01 .. T3-10)."""

from __future__ import annotations

import re
import time
from pathlib import Path

from .harness import (
    ASCII_ORB_CHARS,
    ASCII_SPINNER,
    BRAILLE_SPINNER,
    HALF_BLOCKS,
    ORB_BLOCKS,
    TestCase,
    TestContext,
    TestFailure,
    assert_no_color,
    first_nonspace_col,
    inspect_sgr,
    normalize_caret,
    parse_ansi_lines,
    strip_ansi,
    substring_col,
    welcome_orb_region,
)

SCENARIO_PATH = Path(__file__).resolve().parent / "scenarios.py"

_STRIP_WORDS_RX = re.compile(
    r"^\s*[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]\s+(?!\d+(?:\.\d+)?s\s+esc\b)(.+?)\s{2,}(?:\d+m\d+s|\d+(?:\.\d+)?s)\s+esc to interrupt\s*$"
)
_ASCII_STRIP_WORDS_RX = re.compile(
    r"^\s*[|/\\-]\s+(?!\d+(?:\.\d+)?s\s+esc\b)(.+?)\s{2,}(?:\d+m\d+s|\d+(?:\.\d+)?s)\s+esc to interrupt\s*$"
)


def _slice_spans(spans: list, start_col: int, end_col: int) -> list[tuple[int, object, str]]:
    out: list[tuple[int, object, str]] = []
    col = 0
    for sp in spans:
        w = len(sp.text)
        lo = max(col, start_col)
        hi = min(col + w, end_col)
        if hi > lo:
            out.append((lo - start_col, sp, sp.text[lo - col : hi - col]))
        col += w
    return out


def _t3_01(ctx: TestContext) -> None:
    """Inline top-painted orb clears completely on first prompt submit."""
    s = ctx.new_session("t3_01")
    s.start(size="100x30", inline=True, env={"COLORTERM": "truecolor"})
    f1 = s.grab_fast(ansi=True)
    orb_region = welcome_orb_region(f1)
    if (
        not any(c in ORB_BLOCKS for c in orb_region)
        or "plasma" not in strip_ansi(orb_region)
        or not inspect_sgr(f1.raw).has_truecolor()
    ):
        raise TestFailure(f"Expected TrueColor top-painted inline orb and 'plasma' on launch.\n{f1.dump()}")
    s.submit("::say first-msg", settle=False)
    s.wait_for(r"^\s{2,}first-msg$", history=True)
    time.sleep(0.15)
    snap = s.screen(scrollback=True, full=True)
    rows = snap.plain_rows()
    if len(rows) < 4:
        raise TestFailure(f"Expected at least 4 rows in inline screen, got {len(rows)}.\n{snap.dump()}")
    status_idx = len(rows) - 1
    comp_bottom = status_idx - 1
    if not (rows[comp_bottom].startswith("╰") and rows[comp_bottom].endswith("╯")):
        raise TestFailure(
            f"Missing or malformed composer bottom border at row {comp_bottom}: {rows[comp_bottom]!r}.\n{snap.dump()}"
        )
    comp_top = None
    for idx in range(comp_bottom - 1, max(-1, comp_bottom - 5), -1):
        if rows[idx].startswith("╭") and rows[idx].endswith("╮"):
            comp_top = idx
            break
    if comp_top is None or not (1 <= comp_bottom - comp_top <= 4):
        raise TestFailure(
            f"Missing or malformed composer top border above row {comp_bottom} (comp_top={comp_top}).\n{snap.dump()}"
        )
    for idx in range(comp_top + 1, comp_bottom):
        if not (rows[idx].startswith("│") and rows[idx].endswith("│")):
            raise TestFailure(f"Malformed composer interior row {idx}: {rows[idx]!r}.\n{snap.dump()}")

    above_text = "\n".join(rows[:comp_top])
    if "✦ ::say first-msg" not in above_text or not re.search(r"^\s{2,}first-msg$", above_text, re.M):
        raise TestFailure(f"Expected prompt and reply above composer box.\n{snap.dump()}")

    for idx, ln in enumerate(rows[:comp_top]):
        if any(c in HALF_BLOCKS or c == "∘" for c in ln) or re.search(r"\bplasma\b", ln):
            raise TestFailure(f"Orb debris left at row {idx} after first prompt: {ln!r}.\n{snap.dump()}")
    for idx in range(comp_top, comp_bottom + 1):
        norm_ln = normalize_caret(rows[idx])
        if any(c in HALF_BLOCKS or c == "∘" for c in norm_ln) or re.search(r"\bplasma\b", norm_ln):
            raise TestFailure(f"Orb debris inside composer box at row {idx}: {rows[idx]!r}.\n{snap.dump()}")
    if any(c in HALF_BLOCKS or c == "∘" for c in rows[status_idx]):
        raise TestFailure(f"Orb debris on status row {status_idx}: {rows[status_idx]!r}.\n{snap.dump()}")


def _t3_02(ctx: TestContext) -> None:
    """Fullscreen /home hides orb, aligns panels left, pauses orb ticks; Esc resumes."""
    s = ctx.new_session("t3_02")
    s.start(size="100x30", env={"COLORTERM": "truecolor"})
    pre = s.sample_frames(count=2, interval_s=0.20, ansi=True)
    if not any(c in ORB_BLOCKS for c in pre[0].plain_text()):
        raise TestFailure(f"Expected orb before /home.\n{pre[0].dump()}")
    if welcome_orb_region(pre[0]) == welcome_orb_region(pre[1]):
        raise TestFailure("Orb not animating before /home")

    s.submit("/home", settle=False)
    s.wait_for(r"nothing running|no sessions yet", ignore_case=True)
    time.sleep(0.4)
    h1 = s.grab_fast(ansi=True)
    time.sleep(0.3)
    h2 = s.grab_fast(ansi=True)
    if any(c in ORB_BLOCKS for c in h1.plain_text()):
        raise TestFailure(f"Orb still visible while /home is open.\n{h1.dump()}")
    if normalize_caret(h1.raw) != normalize_caret(h2.raw):
        raise TestFailure("Orb background ticks did not stop while /home is open")

    _, header_ln = h1.find_row(r"\bplasma\b")
    header_col = substring_col(header_ln, "plasma")
    if header_col is None or header_col > 2:
        raise TestFailure(f"/home header 'plasma' not left-aligned: col={header_col}.\n{h1.dump()}")
    _, hint_ln = h1.find_row("enter start a session")
    hint_col = substring_col(hint_ln, "enter start a session")
    if hint_col is None or hint_col > 2:
        raise TestFailure(f"/home hint not left-aligned: col={hint_col}.\n{h1.dump()}")

    _, now_ln = h1.find_row(r"\bnow\b")
    now_col = substring_col(now_ln, "now")
    if now_col is None or now_col > 6:
        raise TestFailure(f"/home panel 'now' not left-aligned: col={now_col}.\n{h1.dump()}")
    _, empty_now_ln = h1.find_row("nothing running")
    empty_now_col = substring_col(empty_now_ln, "nothing running")
    if empty_now_col != now_col:
        raise TestFailure(f"/home 'nothing running' col={empty_now_col} != 'now' col={now_col}.\n{h1.dump()}")

    _, recent_ln = h1.find_row(r"\brecent\b")
    recent_col = substring_col(recent_ln, "recent")
    _, empty_recent_ln = h1.find_row("no sessions yet")
    empty_recent_col = substring_col(empty_recent_ln, "no sessions yet")
    if recent_col is None or empty_recent_col != recent_col:
        raise TestFailure(
            f"/home 'no sessions yet' col={empty_recent_col} != 'recent' col={recent_col}.\n{h1.dump()}"
        )

    s.keys("Escape", settle=False)
    s.wait_for("/ commands", timeout=5.0)
    resumed = s.sample_frames(count=4, interval_s=0.20, ansi=True)
    if not any(c in ORB_BLOCKS for c in resumed[0].plain_text()) or len({welcome_orb_region(f) for f in resumed}) < 2:
        raise TestFailure(f"Expected orb restored and animating after Esc from /home.\n{resumed[0].dump()}")


def _t3_03(ctx: TestContext) -> None:
    """Overlays Ctrl+P and Ctrl+S stop orb ticks while open; Esc restores live orb."""
    s = ctx.new_session("t3_03")
    s.start(size="100x30", env={"COLORTERM": "truecolor"})
    for key, title_rx in (("ctrl+p", r"╭─\s*commands\b"), ("ctrl+s", r"╭─\s*sessions\b")):
        s.keys(key, settle=False)
        s.wait_for(title_rx, timeout=5.0)
        time.sleep(0.25)
        o1 = s.grab_fast(ansi=True)
        time.sleep(0.3)
        o2 = s.grab_fast(ansi=True)
        if not o1.find_rows(title_rx) or "esc close" not in o1.plain_text():
            raise TestFailure(f"Expected {key} overlay with title {title_rx!r} and 'esc close'.\n{o1.dump()}")
        if any(c in ORB_BLOCKS for c in o1.plain_text()):
            raise TestFailure(f"Orb blocks still visible while {key} overlay was open.\n{o1.dump()}")
        if normalize_caret(o1.raw) != normalize_caret(o2.raw):
            raise TestFailure(f"Screen ticks continued while {key} overlay was open")
        s.keys("Escape", settle=False)
        s.wait_for("/ commands", timeout=5.0)
        r1 = s.grab_fast(ansi=True)
        time.sleep(0.25)
        r2 = s.grab_fast(ansi=True)
        if not any(c in ORB_BLOCKS for c in r1.plain_text()) or welcome_orb_region(r1) == welcome_orb_region(r2):
            raise TestFailure(f"Orb did not resume animating after closing {key} overlay.\n{r1.dump()}")


def _t3_04(ctx: TestContext) -> None:
    """Orb resize ladder 120x36 -> 48x20 -> 28x16 -> 8x12 -> 120x36 in fullscreen & inline."""
    for inline in (False, True):
        s = ctx.new_session("t3_04_" + ("inl" if inline else "fs"))
        s.start(size="120x36", inline=inline, env={"COLORTERM": "truecolor"})
        time.sleep(0.2)
        f0 = s.grab_fast()
        _, w0 = f0.find_row("plasma")
        if not (4 <= len([ln for ln in f0.plain_rows() if any(c in ORB_BLOCKS for c in ln)]) <= 7) or (substring_col(w0, "plasma") or 0) < 16:
            raise TestFailure(f"Expected 14x7 orb at 120x36 (inline={inline}).\n{f0.dump()}")

        s.resize("48x20", settle=False)
        time.sleep(0.25)
        f48 = s.grab_fast()
        r48 = [ln for ln in f48.plain_rows() if any(c in ORB_BLOCKS for c in ln)]
        _, w48 = f48.find_row("plasma")
        w48_col = substring_col(w48, "plasma") or 0
        if not (2 <= len(r48) <= 4) or not (9 <= w48_col <= 15):
            raise TestFailure(f"Expected 8x4 mini orb (zero stale 14x7 rows) at 48x20 (inline={inline}), got {len(r48)} rows, wcol={w48_col}.\n{f48.dump()}")

        s.resize("28x16", settle=False)
        time.sleep(0.25)
        f28 = s.grab_fast()
        if any(c in ORB_BLOCKS for c in f28.plain_text()):
            raise TestFailure(f"Expected 1-line mark with zero stale half-blocks at 28x16 (inline={inline}).\n{f28.dump()}")
        _, w28 = f28.find_row("plasma")
        w28_col = substring_col(w28, "plasma")
        if w28_col is None or w28_col > 6:
            raise TestFailure(f"Expected 'plasma' at col<=6 on 28x16 (inline={inline}), got col={w28_col}.\n{f28.dump()}")

        s.resize("8x12", settle=False)
        time.sleep(0.2)
        if s.pane_info()["dead"]:
            raise TestFailure(f"Crashed at 8x12 (inline={inline})")

        s.resize("120x36", settle=False)
        time.sleep(0.25)
        f120 = s.grab_fast()
        _, w120 = f120.find_row("plasma")
        if not (4 <= len([ln for ln in f120.plain_rows() if any(c in ORB_BLOCKS for c in ln)]) <= 7) or (substring_col(w120, "plasma") or 0) < 16:
            raise TestFailure(f"Expected 14x7 orb restored at 120x36 (inline={inline}).\n{f120.dump()}")
        if inline and s.pane_info()["hist"] != 0:
            raise TestFailure(f"Inline orb resize ladder leaked into scrollback (hist={s.pane_info()['hist']})")
        s.stop()


def _t3_05(ctx: TestContext) -> None:
    """Multi-feature combo: orb -> wrapped prompt + held reads + todo + shimmer -> heading/table -> click/Ctrl+O -> resize -> PageUp/End."""
    s = ctx.new_session("t3_05")
    s.start(
        size="120x36",
        yolo=True,
        scenario=SCENARIO_PATH,
        env={"COLORTERM": "truecolor"},
        files={"f0.txt": "alpha\n", "f1.txt": "beta\n"},
    )
    pre = s.sample_frames(count=2, interval_s=0.2, ansi=True)
    if welcome_orb_region(pre[0]) == welcome_orb_region(pre[1]):
        raise TestFailure("Orb did not animate before submit")

    t_combo_start = time.monotonic()
    s.submit(
        "Long wrapped combination prompt requesting read and todo execution across columns [SC:t3_combo_turn]",
        settle=False,
    )
    s.wait_for("Combo step")
    s.wait_for("esc to interrupt")
    live = s.sample_frames(count=5, interval_s=0.10, ansi=True)
    s.provider("release", "t3_gate", sticky=True)
    s.wait_for("t3-combo-done")

    # Verify live spinners animate on BOTH "Combo step" todo row and working strip
    todo_spinners: list[str] = []
    strip_spinners: list[str] = []
    for f in live:
        for ln in f.plain_rows():
            if "Combo step" in ln and "✦" not in ln:
                ch = next((c for c in ln if c in BRAILLE_SPINNER), None)
                if ch:
                    todo_spinners.append(ch)
            if "esc to interrupt" in ln:
                ch = next((c for c in ln if c in BRAILLE_SPINNER), None)
                if ch:
                    strip_spinners.append(ch)
    if len(set(todo_spinners)) < 2:
        raise TestFailure(f"Expected animating todo spinner on 'Combo step', saw {todo_spinners!r}")
    if len(set(strip_spinners)) < 2:
        raise TestFailure(f"Expected animating working-strip spinner, saw {strip_spinners!r}")

    settled = s.screen(full=True)
    r_sum, line_sum = settled.find_row(r"✓\s+called todo, read 2 files\s+▸")
    _, h1 = settled.find_row("Heading")
    if (substring_col(h1, "Heading") or 99) > 10:
        raise TestFailure(f"Heading not left-aligned: {h1!r}")
    settled_txt = settled.plain_text()
    if "│ A │ B │" not in settled_txt or "│ x │ y │" not in settled_txt:
        raise TestFailure(f"Expected markdown table rows in settled output.\n{settled.dump()}")

    # Click grouped summary to expand and back to collapse
    sum_col = max(2, substring_col(line_sum, "called") or 3)
    s.mouse("click", sum_col, r_sum)
    clicked_exp = s.screen(full=True)
    if "f0.txt" not in clicked_exp.plain_text():
        raise TestFailure(f"Clicking grouped summary did not reveal f0.txt.\n{clicked_exp.dump()}")
    s.mouse("click", sum_col, r_sum)
    clicked_col = s.screen(full=True)
    if "f0.txt" in clicked_col.plain_text():
        raise TestFailure(f"Second click on grouped summary did not collapse f0.txt.\n{clicked_col.dump()}")

    # Toggle Ctrl+O expand and back
    s.keys("ctrl+o")
    exp = s.screen(full=True)
    if "f0.txt" not in exp.plain_text():
        raise TestFailure(f"Ctrl+O did not reveal f0.txt.\n{exp.dump()}")
    s.keys("ctrl+o")
    col_snap = s.screen(full=True)
    if "f0.txt" in col_snap.plain_text():
        raise TestFailure(f"Second Ctrl+O did not collapse f0.txt.\n{col_snap.dump()}")

    # Resize 40x16 -> scroll up if needed so wrapped prompt rail is asserted unconditionally -> 160x48
    s.resize("40x16", settle=False)
    time.sleep(0.2)
    s40 = s.grab_fast()
    for _ in range(5):
        if s40.find_rows("Long wrapped"):
            break
        s.keys("PageUp", settle=False)
        time.sleep(0.1)
        s40 = s.grab_fast()
    r_u40, u40 = s40.find_row(r"✦\s+Long wrapped")
    rail40 = substring_col(u40, "Long wrapped")
    if first_nonspace_col(u40) != 1 or rail40 != 3:
        raise TestFailure(f"Wrapped prompt header misaligned at 40x16 (expected ✦@1, text@3): {u40!r}.\n{s40.dump()}")
    rows40 = s40.plain_rows()
    cont40 = []
    for ln in rows40[r_u40 + 1 :]:
        if not ln.strip():
            break
        cont40.append(ln)
    if not cont40:
        raise TestFailure(f"Expected wrapped continuation lines at 40x16.\n{s40.dump()}")
    for ln in cont40:
        if first_nonspace_col(ln) != rail40:
            raise TestFailure(f"Wrapped prompt continuation drifted from col {rail40} at 40x16: {ln!r}.\n{s40.dump()}")
    s.keys("End", settle=False)
    time.sleep(0.1)
    s.resize("160x48", settle=False)
    time.sleep(0.2)

    # Short <=6-word turn to verify TrueColor shimmer on activity strip (respecting 4s activity GAP)
    gap_wait = 4.3 - (time.monotonic() - t_combo_start)
    if gap_wait > 0:
        time.sleep(gap_wait)
    s.submit("::hold t3shim", settle=False)
    s.wait_for("holding partial answer")
    s.wait_for(_STRIP_WORDS_RX.pattern)
    shim_frames = s.sample_frames(count=5, interval_s=0.12, ansi=True)
    s.provider("release", "t3shim", sticky=True)
    s.wait_for("released tail")

    shim_spinners = []
    hue_sigs = []
    rgb_counts = []
    sample_shims = []
    for f in shim_frames:
        cand_idx = None
        cand_match = None
        for idx, ln in enumerate(f.plain_rows()):
            m = _STRIP_WORDS_RX.match(ln)
            if m:
                cand_idx = idx
                cand_match = m
                shim_spinners.append(next(ch for ch in ln if ch in BRAILLE_SPINNER))
                break
        if cand_idx is None or cand_match is None:
            raise TestFailure(f"Live activity strip with shimmer words not found in T3-05.\n{f.dump()}")
        spans = parse_ansi_lines(f.rows[cand_idx])[0]
        shim_spans = _slice_spans(spans, cand_match.start(1), cand_match.end(1))
        shim_rgb_fgs = [sp.fg[1:] for _, sp, txt in shim_spans if sp.fg and sp.fg[0] == "rgb" and txt.strip()]
        rgb_counts.append(len(set(shim_rgb_fgs)))
        sample_shims.append(shim_spans)
        hue_sigs.append(tuple((off, sp.fg, txt) for off, sp, txt in shim_spans if sp.fg))
    if sum(1 for c in rgb_counts if c >= 2) < 3:
        raise TestFailure(
            f"Expected >= 2 TrueColor RGB hues within shimmer text in >= 3/5 frames "
            f"(got counts={rgb_counts!r}): {sample_shims!r}"
        )
    if len(set(shim_spinners)) < 2:
        raise TestFailure(f"Expected spinner animation on T3-05 shimmer strip, saw {shim_spinners!r}")
    if len(set(hue_sigs)) < 2:
        raise TestFailure(f"Expected shifting TrueColor shimmer positions across frames: {hue_sigs!r}")

    # Scroll up / End
    s.submit("::long 30", settle=False)
    s.wait_for("END-OF-LONG 30")
    s.keys("PageUp", settle=False)
    s.wait_for(r"↓\s+\d+\s+(?:more|rows below)")
    s.keys("End", settle=False)
    s.wait_for(r"↓\s+\d+\s+(?:more|rows below)", gone=True)


def _t3_06(ctx: TestContext) -> None:
    """Inline welcome resizes (80x24 -> 44x16 -> 80x24) produce history_size == 0."""
    s = ctx.new_session("t3_06")
    s.start(size="80x24", inline=True, env={"COLORTERM": "truecolor"})
    time.sleep(0.25)
    for sz in ("44x16", "80x24"):
        s.resize(sz, settle=False)
        time.sleep(0.3)
    info = s.pane_info()
    if info["dead"]:
        raise TestFailure("Session died during inline welcome resizes")
    if info["hist"] != 0:
        raise TestFailure(f"Inline welcome resizes leaked into tmux scrollback (history_size={info['hist']})")
    snap = s.grab_fast()
    orb_rows = [ln for ln in snap.plain_rows() if any(c in ORB_BLOCKS for c in ln)]
    if not (4 <= len(orb_rows) <= 7) or "plasma" not in snap.plain_text():
        raise TestFailure(f"Expected 14x7 orb and 'plasma' after final 80x24 resize.\n{snap.dump()}")


def _t3_07(ctx: TestContext) -> None:
    """Light + 256-color + ASCII glyphs + compact reads + live shimmer."""
    s = ctx.new_session("t3_07")
    s.start(
        size="100x32",
        yolo=True,
        scenario=SCENARIO_PATH,
        files={f"f{i}.txt": f"d{i}\n" for i in range(3)},
        env={
            "PLASMA_BACKGROUND": "light",
            "PLASMA_COLOR": "256",
            "PLASMA_GLYPHS": "ascii",
        },
    )
    time.sleep(0.25)
    w = s.grab_fast(ansi=True)
    w_orb_rows = [strip_ansi(ln) for ln in welcome_orb_region(w).splitlines()]
    w_orb_hits = [ln for ln in w_orb_rows if any(c in "*#@" for c in ln[1:15])]
    if len(w_orb_hits) < 2 or "plasma" not in w.plain_text():
        raise TestFailure(f"Expected ASCII orb and 'plasma' on welcome screen.\n{w.dump()}")

    t_act0 = time.monotonic()
    s.submit("::reads 3", settle=False)
    s.wait_for("3 reads done")
    settled = s.screen(ansi=True, full=True)

    s.submit("[SC:hold_ascii light-shim]", settle=False)
    s.wait_for("holding ascii")
    live_ascii = s.grab_fast(ansi=True)
    s.provider("release", "light-shim", sticky=True)
    s.wait_for("released ascii")

    for label, snap in (("welcome", w), ("settled", settled), ("live_ascii", live_ascii)):
        rep = inspect_sgr(snap.raw)
        if rep.has_truecolor() or not rep.has_256():
            raise TestFailure(f"{label} expected 256-color without TrueColor: 256={len(rep.c256_fgs)}, rgb={len(rep.rgb_fgs)}")
        for ch in snap.plain_text():
            if ord(ch) > 127:
                raise TestFailure(f"Found non-ASCII char {ch!r} in {label}.\n{snap.dump()}")
    if not re.search(r"^\s*\+\s+read\s+3\s+files\s+>", settled.plain_text(), re.M) or "f0.txt" in settled.plain_text():
        raise TestFailure(f"Expected collapsed ASCII '+ read 3 files  >' summary without f0.txt.\n{settled.dump()}")

    # Respect 4s activity GAP before submitting ::hold shim256 (avoids [SC:...] SC_RE collision)
    gap_wait = 4.3 - (time.monotonic() - t_act0)
    if gap_wait > 0:
        time.sleep(gap_wait)
    s.submit("::hold shim256", settle=False)
    s.wait_for("holding partial answer")
    s.wait_for(_ASCII_STRIP_WORDS_RX.pattern)
    live_frames = s.sample_frames(count=5, interval_s=0.12, ansi=True)
    s.provider("release", "shim256", sticky=True)
    s.wait_for("released tail")

    spinners = []
    hue_sigs = []
    c256_counts = []
    sample_shims = []
    for idx_f, f in enumerate(live_frames):
        rep = inspect_sgr(f.raw)
        if rep.has_truecolor() or not rep.has_256():
            raise TestFailure(f"live[{idx_f}] expected 256-color without TrueColor: 256={len(rep.c256_fgs)}, rgb={len(rep.rgb_fgs)}")
        cand_idx = None
        cand_match = None
        rows_f = f.plain_rows()
        for idx, ln in enumerate(rows_f):
            m = _ASCII_STRIP_WORDS_RX.match(ln)
            if m:
                cand_idx = idx
                cand_match = m
                spinners.append(next(ch for ch in ln.lstrip() if ch in ASCII_SPINNER))
                break
        if cand_idx is None or cand_match is None:
            raise TestFailure(f"ASCII live activity strip with shimmer words not found.\n{f.dump()}")
        for row_idx in range(cand_idx, len(rows_f)):
            for ch in rows_f[row_idx]:
                if ord(ch) > 127:
                    raise TestFailure(f"Found non-ASCII UI chrome char {ch!r} at row {row_idx} in live[{idx_f}].\n{f.dump()}")
        spans = parse_ansi_lines(f.rows[cand_idx])[0]
        shim_spans = _slice_spans(spans, cand_match.start(1), cand_match.end(1))
        shim_256_fgs = [sp.fg[1] for _, sp, txt in shim_spans if sp.fg and sp.fg[0] == "256" and txt.strip()]
        c256_counts.append(len(set(shim_256_fgs)))
        sample_shims.append(shim_spans)
        hue_sigs.append(tuple((off, sp.fg, txt) for off, sp, txt in shim_spans if sp.fg))
    if sum(1 for c in c256_counts if c >= 2) < 3:
        raise TestFailure(
            f"Expected >= 2 256-color hues within shimmer text in >= 3/5 frames "
            f"(got counts={c256_counts!r}): {sample_shims!r}"
        )
    if len(set(spinners)) < 2:
        raise TestFailure(f"Expected ASCII spinner animation on activity strip, saw {spinners!r}")
    if len(set(hue_sigs)) < 2:
        raise TestFailure(f"Expected shifting 256-color shimmer positions across frames: {hue_sigs!r}")


def _t3_08(ctx: TestContext) -> None:
    """Inline /settings toggle tools compact -> full + resize 70x26 + Ctrl+L reprints expanded output."""
    s = ctx.new_session("t3_08")
    s.start(size="100x30", inline=True, yolo=True, scenario=SCENARIO_PATH)
    s.submit("[SC:shell_clean_ab]", settle=False)
    s.wait_for("shell-clean-done", history=True)
    pre = s.screen(scrollback=True, full=True)
    pre_txt = pre.plain_text()
    if "OUT_A" in pre_txt or ("printf" not in pre_txt and "✓" not in pre_txt):
        raise TestFailure(f"Expected collapsed shell call ('printf'/'✓') with OUT_A hidden in compact inline mode.\n{pre.dump()}")

    s.submit("/settings", settle=False)
    s.wait_for(r"╭─\s*settings\b", timeout=5.0)
    # Navigate down until the cursor sits specifically on `tool calls`, then press Right
    for _ in range(25):
        snap_set = s.grab_fast()
        if snap_set.find_rows(r"^\s*(?:│\s*)?›\s+tool calls\b"):
            s.keys("Right", settle=False)
            time.sleep(0.1)
            break
        s.keys("Down", settle=False)
        time.sleep(0.05)
    else:
        raise TestFailure(f"Could not navigate to 'tool calls' row in /settings.\n{s.grab_fast().dump()}")

    state_file = s.session_dir / "state/plasma/state.toml"
    state_txt = state_file.read_text() if state_file.is_file() else ""
    if 'tools = "full"' not in state_txt:
        raise TestFailure(f"Failed to toggle tools = full via /settings.\n{s.grab_fast().dump()}")
    for unwanted in ("screen =", "thinking =", "theme ="):
        if unwanted in state_txt:
            raise TestFailure(f"Unintended settings mutation {unwanted!r} in state.toml: {state_txt!r}")

    s.keys("Escape", settle=False)
    time.sleep(0.15)
    s.resize("70x26", settle=False)
    time.sleep(0.15)
    s.keys("ctrl+l", settle=False)
    s.wait_for("OUT_A", history=True)
    post = s.screen(scrollback=True, full=True)
    post_txt = post.plain_text()
    if "OUT_A" not in post_txt or "OUT_B" not in post_txt or "⎿" not in post_txt:
        raise TestFailure(f"Expected Ctrl+L reprint to reveal OUT_A/OUT_B under '⎿'.\n{post.dump()}")


def _t3_09(ctx: TestContext) -> None:
    """Subagent ::spawn 2 animates live agents panel & transcript, collapses on finish, expands on click."""
    s = ctx.new_session("t3_09")
    s.start(size="120x36", yolo=True, env={"COLORTERM": "truecolor"})
    s.submit('::spawn 2 --child "::hold c{i}"', settle=False)
    s.wait_for(r"child-0", timeout=20.0)
    s.wait_for(r"2 subagents", timeout=20.0)
    live = s.sample_frames(count=5, interval_s=0.10, ansi=True)
    s.provider("release", "c0", sticky=True)
    s.provider("release", "c1", sticky=True)
    s.wait_for("spawned 2", timeout=20.0)

    trans_spinners: list[str] = []
    panel_spinners: list[str] = []
    for idx_f, f in enumerate(live):
        rows = f.plain_rows()
        main_idx = next(
            (i for i, ln in enumerate(rows) if re.search(r"›\s+[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]\s+main\b", ln)),
            None,
        )
        if main_idx is None:
            raise TestFailure(f"Live agents panel 'main' row not found in frame {idx_f}.\n{f.dump()}")

        above_rows = rows[:main_idx]
        panel_rows = rows[main_idx + 1 :]

        frame_trans = [
            m.group(1)
            for ln in above_rows
            for m in [re.search(r"^\s+([⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏])\s+child-0\b", ln)]
            if m
        ]
        frame_panel = [
            m.group(1)
            for ln in panel_rows
            for m in [re.search(r"^\s{2}([⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏])\s+child-0\b", ln)]
            if m
        ]
        if not frame_trans:
            raise TestFailure(
                f"Live transcript 'child-0' row not found above main_idx={main_idx} in frame {idx_f}.\n{f.dump()}"
            )
        if not frame_panel:
            raise TestFailure(
                f"Live agents-panel 'child-0' row not found below main_idx={main_idx} in frame {idx_f}.\n{f.dump()}"
            )
        if not any(re.search(r"^\s{2}[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]\s+child-1\b", ln) for ln in panel_rows):
            raise TestFailure(
                f"Live agents-panel 'child-1' row not found below main_idx={main_idx} in frame {idx_f}.\n{f.dump()}"
            )
        if "2 subagents" not in rows[-1]:
            raise TestFailure(f"Expected '2 subagents' on status row in frame {idx_f}.\n{f.dump()}")

        trans_spinners.extend(frame_trans)
        panel_spinners.extend(frame_panel)

    if len(set(trans_spinners)) < 2 or len(set(panel_spinners)) < 2:
        raise TestFailure(
            f"Expected animated braille spinners on transcript ({trans_spinners!r}) and agents panel ({panel_spinners!r})"
        )

    settled = s.screen(full=True)
    if "click to expand" not in settled.plain_text() or "⎿" in settled.plain_text():
        raise TestFailure(f"Expected collapsed subagent with 'click to expand' and no '⎿'.\n{settled.dump()}")
    pre_clicks = len(settled.find_rows(r"click to expand"))
    r_sub, line_sub = settled.find_row(r"✓\s+child-0\b")
    col = max(2, substring_col(line_sub, "child-0") or 3)
    s.mouse("click", col, r_sub)
    after_click = s.screen(full=True)
    after_rows = after_click.plain_rows()
    if len(after_click.find_rows(r"click to expand")) != pre_clicks - 1:
        raise TestFailure(f"Expected click to decrement 'click to expand' count from {pre_clicks}.\n{after_click.dump()}")
    if "click to expand" in after_rows[r_sub]:
        raise TestFailure(f"Expected 'click to expand' removed from clicked row {r_sub}.\n{after_click.dump()}")
    if r_sub + 1 >= len(after_rows) or "⎿" not in after_rows[r_sub + 1]:
        raise TestFailure(f"Expected expanded subagent output '⎿' at row {r_sub + 1}.\n{after_click.dump()}")


def _t3_10(ctx: TestContext) -> None:
    """NO_COLOR=1 + Blocks glyphs: zero color SGR, ░▒▓ orb, ✦ hang, ▸/▾, braille & bold shimmer."""
    s = ctx.new_session("t3_10")
    s.start(
        size="100x32",
        yolo=True,
        files={f"f{i}.txt": f"t{i}\n" for i in range(3)},
        env={"NO_COLOR": "1"},
    )
    time.sleep(0.25)
    w = s.grab_fast(ansi=True)
    assert_no_color(w.raw, "T3-10 welcome")
    if not any(c in "░▒▓" for c in welcome_orb_region(w)):
        raise TestFailure(f"Expected shaded mono blocks (░▒▓) orb.\n{w.dump()}")

    # Run ::hold mono-test first so session.activity fires immediately without 4s GAP.
    # Bold band (from_head <= 1) has a 6*55ms = 330ms off-string gap; interval_s=0.18 guarantees >= 3/5 bold frames.
    s.submit("::hold mono-test", settle=False)
    s.wait_for("holding partial answer")
    s.wait_for(_STRIP_WORDS_RX.pattern)
    live_frames = s.sample_frames(count=5, interval_s=0.18, ansi=True)
    s.provider("release", "mono-test", sticky=True)
    s.wait_for("released tail")

    spinners = []
    bold_counts = []
    bold_sigs = []
    for idx_f, f in enumerate(live_frames):
        assert_no_color(f.raw, f"T3-10 live[{idx_f}]")
        cand_idx = None
        cand_match = None
        for idx, ln in enumerate(f.plain_rows()):
            m = _STRIP_WORDS_RX.match(ln)
            if m:
                cand_idx = idx
                cand_match = m
                spinners.append(next(ch for ch in ln if ch in BRAILLE_SPINNER))
                break
        if cand_idx is None or cand_match is None:
            raise TestFailure(f"NO_COLOR live activity strip with shimmer words not found.\n{f.dump()}")
        spans = parse_ansi_lines(f.rows[cand_idx])[0]
        shim_spans = _slice_spans(spans, cand_match.start(1), cand_match.end(1))
        bold_band = tuple((off, txt) for off, sp, txt in shim_spans if sp.bold and txt.strip())
        bold_counts.append(len(bold_band))
        bold_sigs.append(bold_band)
    if len(set(spinners)) < 2:
        raise TestFailure(f"Expected animated braille spinner under NO_COLOR=1, saw {spinners!r}")
    if sum(1 for b in bold_counts if b > 0) < 3 or len({b for b in bold_sigs if b}) < 2:
        raise TestFailure(f"Expected shifting bold shimmer under NO_COLOR=1 (counts={bold_counts!r}): {bold_sigs!r}")

    wrapped_prompt = (
        "This wrapped user prompt verifies monochrome blocks mode alignment across "
        "multiple wrapped transcript lines cleanly"
    )
    assert len(wrapped_prompt) >= 108
    s.submit(wrapped_prompt, settle=False)
    s.wait_for(r"ok#\d+")
    s.submit("::reads 3", settle=False)
    s.wait_for("3 reads done")
    settled = s.screen(ansi=True, full=True)
    assert_no_color(settled.raw, "T3-10 settled")

    r_u, u_line = settled.find_row(r"✦\s+This wrapped user prompt")
    rail = substring_col(u_line, "This wrapped")
    if first_nonspace_col(u_line) != 1 or rail != 3:
        raise TestFailure(f"Wrapped prompt header misaligned (expected ✦@1, text@3): {u_line!r}.\n{settled.dump()}")
    rows_s = settled.plain_rows()
    cont = []
    for ln in rows_s[r_u + 1 :]:
        if not ln.strip():
            break
        cont.append(ln)
    if not cont:
        raise TestFailure(f"Expected wrapped continuation line(s) at 100 cols.\n{settled.dump()}")
    for ln in cont:
        if first_nonspace_col(ln) != rail:
            raise TestFailure(f"Wrapped prompt continuation drifted from col {rail}: {ln!r}.\n{settled.dump()}")

    txt = settled.plain_text()
    if not re.search(r"^\s*✓\s+read\s+3\s+files.*▸", txt, re.M):
        raise TestFailure(f"Expected collapsed '✓ read 3 files ... ▸' under NO_COLOR=1.\n{settled.dump()}")

    s.keys("ctrl+o")
    exp = s.screen(ansi=True, full=True)
    assert_no_color(exp.raw, "T3-10 expanded")
    exp_txt = exp.plain_text()
    if "▾" not in exp_txt or "f0.txt" not in exp_txt:
        raise TestFailure(f"Expected Ctrl+O to reveal '▾' and 'f0.txt' under NO_COLOR=1.\n{exp.dump()}")


TESTS: list[TestCase] = [
    TestCase("T3-01", 3, "E5+E6", "Inline top orb cleanup on first prompt", _t3_01),
    TestCase("T3-02", 3, "E5+E2", "Fullscreen /home hides orb and pauses ticks", _t3_02),
    TestCase("T3-03", 3, "E5+E6", "Overlays Ctrl+P and Ctrl+S pause orb ticks", _t3_03),
    TestCase("T3-04", 3, "E5+E6+E2", "Orb resize ladder in fullscreen & inline", _t3_04),
    TestCase("T3-05", 3, "E1+E2+E3+E4+E5", "Full combo: orb -> held reads/todo -> click/Ctrl+O -> resize -> scroll", _t3_05),
    TestCase("T3-06", 3, "E5+E6", "Inline welcome resize keeps history_size == 0", _t3_06),
    TestCase("T3-07", 3, "E1+E3+E4+E5+E6", "Light + 256-color + ASCII + compact + shimmer", _t3_07),
    TestCase("T3-08", 3, "E1+E3+E6", "Inline /settings tools=full + resize + Ctrl+L reprint", _t3_08),
    TestCase("T3-09", 3, "E3+E4+E2", "Subagent spawn live panel/spinners & click-to-expand", _t3_09),
    TestCase("T3-10", 3, "E2+E3+E4+E5+E6", "NO_COLOR=1 + Blocks glyphs full-session matrix", _t3_10),
]
