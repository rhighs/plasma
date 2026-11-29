"""Tier 4 Real-World Application Scenarios (6 cases: T4-01 .. T4-06)."""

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
    display_width,
    first_nonspace_col,
    inspect_sgr,
    normalize_caret,
    parse_ansi_lines,
    strip_ansi,
    substring_col,
    welcome_orb_region,
)
from .mocks import LocalHttpServer, mcp_config_toml, write_mock_mcp_server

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


def _t4_01(ctx: TestContext) -> None:
    """Full-Stack Bug Fix Workflow."""
    s = ctx.new_session("t4_01")
    s.start(
        size="120x36",
        yolo=True,
        git=True,
        scenario=SCENARIO_PATH,
        env={"COLORTERM": "truecolor"},
        files={
            "Cargo.toml": '[package]\nname = "demo"\nversion = "0.1.0"\n',
            "src/lib.rs": "pub fn add(a: i32, b: i32) -> i32 { a - b }\n",
            "src/main.rs": "fn main() { println!(\"{}\", demo::add(2, 3)); }\n",
        },
    )
    pre = s.sample_frames(count=3, interval_s=0.15, ansi=True)
    orb0 = welcome_orb_region(pre[0])
    if (
        len({welcome_orb_region(f) for f in pre}) < 2
        or not any(c in ORB_BLOCKS for c in orb0)
        or "plasma" not in strip_ansi(orb0)
        or not inspect_sgr(orb0).has_truecolor()
        or not re.search(r"\bmain\b", pre[-1].plain_text())
    ):
        raise TestFailure(f"T4-01 welcome orb/branch check failed.\n{pre[0].dump()}")

    s.submit(
        "Please investigate the bug in src/lib.rs across the workspace and explain the root cause cleanly [SC:t4_01_turn1]",
        settle=False,
    )
    s.wait_for("Investigate bug")
    s.wait_for(_STRIP_WORDS_RX.pattern)
    live = s.sample_frames(count=5, interval_s=0.10, ansi=True)
    s.provider("release", "t4_1")
    s.wait_for("t401-turn1-done", timeout=20.0)

    todo_spinners: list[str] = []
    strip_spinners: list[str] = []
    hue_sigs = []
    rgb_counts = []
    sample_shims = []
    for f in live:
        cand_idx = None
        cand_match = None
        for idx, ln in enumerate(f.plain_rows()):
            if "Investigate bug" in ln and "✦" not in ln:
                ch = next((c for c in ln if c in BRAILLE_SPINNER), None)
                if ch:
                    todo_spinners.append(ch)
            m = _STRIP_WORDS_RX.match(ln)
            if m and cand_idx is None:
                cand_idx = idx
                cand_match = m
                strip_spinners.append(next(c for c in ln if c in BRAILLE_SPINNER))
        if cand_idx is None or cand_match is None:
            raise TestFailure(f"Live activity strip with shimmer words not found in T4-01.\n{f.dump()}")
        spans = parse_ansi_lines(f.rows[cand_idx])[0]
        shim_spans = _slice_spans(spans, cand_match.start(1), cand_match.end(1))
        shim_rgb_fgs = [sp.fg[1:] for _, sp, txt in shim_spans if sp.fg and sp.fg[0] == "rgb" and txt.strip()]
        rgb_counts.append(len(set(shim_rgb_fgs)))
        sample_shims.append(shim_spans)
        hue_sigs.append(tuple((off, sp.fg, txt) for off, sp, txt in shim_spans if sp.fg))
    if len(set(todo_spinners)) < 2:
        raise TestFailure(f"Expected animating todo spinner on 'Investigate bug', saw {todo_spinners!r}")
    if len(set(strip_spinners)) < 2:
        raise TestFailure(f"Expected animating activity-strip spinner, saw {strip_spinners!r}")
    if sum(1 for c in rgb_counts if c >= 2) < 3:
        raise TestFailure(
            f"Expected >= 2 TrueColor RGB hues within shimmer text in >= 3/5 frames "
            f"(got counts={rgb_counts!r}): {sample_shims!r}"
        )
    if len(set(hue_sigs)) < 2:
        raise TestFailure(f"Expected shifting TrueColor shimmer positions across frames: {hue_sigs!r}")

    s1 = s.screen(full=True)
    _, u1 = s1.find_row(r"✦\s+Please investigate")
    _, h1 = s1.find_row("Root Cause")
    _, h2 = s1.find_row("Summary")
    rail = substring_col(u1, "Please")
    if not (rail == substring_col(h1, "Root Cause") == substring_col(h2, "Summary")):
        raise TestFailure(f"T4-01 heading/prompt rail mismatch: rail={rail}.\n{s1.dump()}")
    h1_pre = h1[: h1.index("Root Cause")]
    h1_suf = h1[h1.index("Root Cause") + len("Root Cause") :]
    h2_pre = h2[: h2.index("Summary")]
    h2_suf = h2[h2.index("Summary") + len("Summary") :]
    if "━" in h1_pre or "─" in h1_pre or "━" not in h1_suf:
        raise TestFailure(f"T4-01 H1 rule must be trailing '━' only: {h1!r}.\n{s1.dump()}")
    if "━" in h2_pre or "─" in h2_pre or "─" not in h2_suf:
        raise TestFailure(f"T4-01 H2 rule must be trailing '─' only: {h2!r}.\n{s1.dump()}")
    txt1 = s1.plain_text()
    if "pub fn add" not in txt1 or "│ src/lib.rs" not in txt1:
        raise TestFailure(f"Expected rust fence and table rendered in Turn 1.\n{s1.dump()}")
    r_sum, _ = s1.find_row(r"^\s*✓\s+.*▸")
    r_h1, _ = s1.find_row("Root Cause")
    summary_slice = "\n".join(s1.plain_rows()[r_sum:r_h1])
    if "Cargo.toml" in summary_slice or "src/lib.rs" in summary_slice or "⎿" in txt1:
        raise TestFailure(f"Expected tool details hidden behind grouped '▸' summary in Turn 1.\n{s1.dump()}")

    # Turn 2: edit diff + failing shell (exit 101) + passing shell
    s.submit("[SC:t4_01_turn2]", settle=False)
    s.wait_for("t401-turn2-done", timeout=20.0)
    s2 = s.screen(full=True)
    txt2 = s2.plain_text()
    for must in ("a - b", "a + b", "exit 101", "FAIL_STDERR"):
        if must not in txt2:
            raise TestFailure(f"T4-01 expected {must!r} visible in Turn 2.\n{s2.dump()}")
    r_sh, _ = s2.find_row(r"^\s*✓\s+shell\s+\$\s+echo cargo_test_ok\s*$")
    rows2 = s2.plain_rows()
    if rows2[r_sh + 1].strip() != "":
        raise TestFailure(f"Expected blank row below collapsed passing shell header.\n{s2.dump()}")
    if any("cargo_test_ok" in ln and "$" not in ln for ln in rows2) or re.search(
        r"^\s*⎿\s+cargo_test_ok\b", txt2, re.M
    ):
        raise TestFailure(f"Expected passing shell output collapsed in compact mode.\n{s2.dump()}")

    # TAIL_GAP = 1 and todo_gap = 1
    r_ans, _ = s2.find_row("t401-turn2-done")
    r_tasks, _ = s2.find_row(r"^\s*Tasks\b")
    r_todo, _ = s2.find_row("Investigate bug")
    r_box = next(i for i, ln in enumerate(rows2) if i > r_ans and "╭" in ln)
    if r_tasks - r_ans != 2 or rows2[r_ans + 1].strip() != "":
        raise TestFailure(f"Expected todo_gap=1 (r_tasks-r_ans==2), got {r_tasks - r_ans}.\n{s2.dump()}")
    if r_box - r_todo != 2 or rows2[r_box - 1].strip() != "":
        raise TestFailure(f"Expected TAIL_GAP=1 (r_box-r_todo==2), got {r_box - r_todo}.\n{s2.dump()}")

    # Toggle Ctrl+O expand/collapse + PageUp/End
    s.keys("ctrl+o")
    if s.grab_fast().find_rows(r"↓\s+\d+\s+(?:more|rows below)"):
        s.keys("End", settle=False)
        s.wait_for(r"↓\s+\d+\s+(?:more|rows below)", gone=True)
    exp2 = s.screen(full=True)
    if not re.search(r"^\s*⎿\s+cargo_test_ok\s*$", exp2.plain_text(), re.M):
        raise TestFailure(f"Ctrl+O did not expand passing shell output.\n{exp2.dump()}")
    s.keys("ctrl+o")
    col2 = s.screen(full=True)
    r_sh2, _ = col2.find_row(r"^\s*✓\s+shell\s+\$\s+echo cargo_test_ok\s*$")
    if re.search(r"^\s*⎿\s+cargo_test_ok\b", col2.plain_text(), re.M) or col2.plain_rows()[r_sh2 + 1].strip() != "":
        raise TestFailure(f"Second Ctrl+O did not collapse passing shell output.\n{col2.dump()}")
    s.keys("PageUp", settle=False)
    s.wait_for(r"↓\s+\d+\s+(?:more|rows below)")
    s.keys("End", settle=False)
    s.wait_for(r"↓\s+\d+\s+(?:more|rows below)", gone=True)
    if "t401-turn2-done" not in s.screen(full=True).plain_text():
        raise TestFailure("End did not restore 't401-turn2-done' at transcript tail")


def _t4_02(ctx: TestContext) -> None:
    """Interactive Inline Shell + Code Edit + History Wheel + Resize + /exit."""
    s = ctx.new_session("t4_02")
    s.start(
        size="100x30",
        inline=True,
        yolo=True,
        git=True,
        scenario=SCENARIO_PATH,
        env={"COLORTERM": "truecolor"},
        files={"app.py": "def hello():\n    return 'app'\n"},
    )
    time.sleep(0.2)
    f0 = s.grab_fast(ansi=True)
    orb0 = welcome_orb_region(f0)
    if s.pane_info()["hist"] != 0:
        raise TestFailure("Inline launch orb polluted scrollback")
    if (
        not any(c in ORB_BLOCKS for c in orb0)
        or "plasma" not in strip_ansi(orb0)
        or not inspect_sgr(orb0).has_truecolor()
    ):
        raise TestFailure(f"Expected TrueColor top-painted inline orb and 'plasma' on launch.\n{f0.dump()}")

    # Establish active session before user ! shell command
    s.submit("::say inline-init", settle=False)
    s.wait_for(r"^\s+inline-init\s*$", history=True)

    # User ! shell command
    s.keys("!", settle=False)
    time.sleep(0.1)
    s.submit('git status -s && printf "INLINE_SHELL_%s\\n" OK', settle=False)
    s.wait_for(r"^\s*⎿\s+INLINE_SHELL_OK\s*$", history=True)

    # Model turn with 4 tight calls + unlabeled fence + table
    s.submit("[SC:t4_02_turn]", settle=False)
    s.wait_for("inline-turn-done", history=True, timeout=20.0)
    # Commit the full t4_02_turn block into inline scrollback so fence/table/done are all visible outside the 5-row tail
    s.submit("::say inline-tail", settle=False)
    s.wait_for(r"^\s+inline-tail\s*$", history=True)
    snap = s.screen(scrollback=True, full=True)
    rows = snap.plain_rows()
    if len(rows) < 4:
        raise TestFailure(f"Expected at least 4 rows in inline screen, got {len(rows)}.\n{snap.dump()}")
    status_idx = len(rows) - 1
    comp_bottom = status_idx - 1
    if not (rows[comp_bottom].startswith("╰") and rows[comp_bottom].endswith("╯")):
        raise TestFailure(f"Malformed composer bottom border at row {comp_bottom}: {rows[comp_bottom]!r}.\n{snap.dump()}")
    comp_top = next(
        (i for i in range(comp_bottom - 1, max(-1, comp_bottom - 5), -1) if rows[i].startswith("╭") and rows[i].endswith("╮")),
        None,
    )
    if comp_top is None or not (1 <= comp_bottom - comp_top <= 4):
        raise TestFailure(f"Missing or malformed composer top border above row {comp_bottom}.\n{snap.dump()}")
    for idx in range(comp_top + 1, comp_bottom):
        if not (rows[idx].startswith("│") and rows[idx].endswith("│")):
            raise TestFailure(f"Malformed composer interior row {idx}: {rows[idx]!r}.\n{snap.dump()}")
    for idx, ln in enumerate(rows[:comp_top]):
        if any(c in HALF_BLOCKS or c == "∘" for c in ln) or re.search(r"\bplasma\b(?!\s+injected)", ln):
            raise TestFailure(f"Orb debris left at row {idx} after inline prompt: {ln!r}.\n{snap.dump()}")
    for idx in range(comp_top, comp_bottom + 1):
        norm_ln = normalize_caret(rows[idx])
        if any(c in HALF_BLOCKS or c == "∘" for c in norm_ln) or re.search(r"\bplasma\b(?!\s+injected)", norm_ln):
            raise TestFailure(f"Orb debris inside composer box at row {idx}: {rows[idx]!r}.\n{snap.dump()}")
    if any(c in HALF_BLOCKS or c == "∘" for c in rows[status_idx]):
        raise TestFailure(f"Orb debris on status row {status_idx}: {rows[status_idx]!r}.\n{snap.dump()}")

    r_c1, _ = snap.find_row(r"^\s*✓\s+read\b.*app\.py")
    if (
        r_c1 + 3 >= len(rows)
        or not re.search(r"^\s*✓\s+grep\b.*hello", rows[r_c1 + 1])
        or not re.search(r"^\s*✓\s+read\b.*app\.py", rows[r_c1 + 2])
        or not re.search(r"^\s*✓\s+grep\b.*app", rows[r_c1 + 3])
    ):
        raise TestFailure(f"Expected 4 consecutive tight tool rows starting at {r_c1}.\n{snap.dump()}")

    r_code, _ = snap.find_row("plain_inline_code")
    if rows[r_code - 1].strip() != "" or rows[r_code + 1].strip() != "":
        raise TestFailure(f"Unlabeled inline fence had unexpected header/padding row.\n{snap.dump()}")

    r_hdr, _ = snap.find_row(r"│\s*Key\s*│\s*Val\s*│")
    r_k2, _ = snap.find_row(r"│\s*k2\s*│\s*v2\s*│")
    dividers = [ln for ln in rows[r_hdr : r_k2 + 2] if "├" in ln]
    if len(dividers) != 1:
        raise TestFailure(f"Expected 1 header divider in inline table, found {len(dividers)}.\n{snap.dump()}")

    # Retained history PageUp + wheel + Esc
    s.keys("PageUp", settle=False)
    s.wait_for(r"history.*Esc to return", ignore_case=True)
    s.mouse("wheel-up", 20, 20, n=2)
    s.mouse("wheel-down", 20, 20, n=2)
    s.keys("Escape", settle=False)
    s.wait_for(r"history.*Esc to return", gone=True, ignore_case=True)

    # Resize + Ctrl+L
    s.resize("52x18", settle=False)
    time.sleep(0.15)
    s.keys("ctrl+l")
    s.wait_for("inline-turn-done", history=True)
    post = s.screen(scrollback=True, full=True)
    post_txt = post.plain_text()
    post_rows = post.plain_rows()
    if "inline-turn-done" not in post_txt or "plain_inline_code" not in post_txt:
        raise TestFailure(f"Expected inline-turn-done and plain_inline_code after 52x18 resize + Ctrl+L.\n{post.dump()}")
    if max(display_width(ln) for ln in post_rows) > 52:
        raise TestFailure(f"Row exceeded 52 cols after inline resize.\n{post.dump()}")
    for idx, ln in enumerate(post_rows):
        norm_ln = normalize_caret(ln)
        if any(c in HALF_BLOCKS or c == "∘" for c in norm_ln) or re.search(r"\bplasma\b(?!\s+injected)", norm_ln):
            raise TestFailure(f"Orb debris after resize + Ctrl+L at row {idx}: {ln!r}.\n{post.dump()}")

    # Clean /exit
    s.submit("/exit", settle=False)
    deadline = time.monotonic() + 8.0
    while time.monotonic() < deadline:
        info = s.pane_info()
        if info["dead"]:
            break
        time.sleep(0.05)
    else:
        raise TestFailure("/exit did not terminate inline TUI")
    if info["status"] != "0":
        raise TestFailure(f"Expected /exit status 0, got {info['status']}")
    post_exit = s.grab_fast()
    post_exit_txt = post_exit.plain_text()
    for chrome in ("╭", "╰", "alpha"):
        if chrome in post_exit_txt:
            raise TestFailure(f"Expected composer/status chrome {chrome!r} erased after /exit.\n{post_exit.dump()}")


def _t4_03(ctx: TestContext) -> None:
    """Subagent Audit + Permission Gate + Click Expand & Scroll Return."""
    s = ctx.new_session("t4_03")
    s.start(
        size="120x36",
        yolo=False,
        scenario=SCENARIO_PATH,
        env={"COLORTERM": "truecolor"},
        files={"config.json": '{"ok": true}\n'},
    )
    # Turn 1: 2 subagents
    s.submit('::spawn 2 --child "::hold c{i}"', settle=False)
    s.wait_for("child-0", timeout=20.0)
    s.wait_for("2 subagents", timeout=20.0)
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
        if "2 subagents" not in rows[-1]:
            raise TestFailure(f"Expected '2 subagents' on status row in frame {idx_f}.\n{f.dump()}")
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
        if not frame_trans or not frame_panel:
            raise TestFailure(f"Missing live child-0 spinner above/below main_idx={main_idx}.\n{f.dump()}")
        if not any(re.search(r"^\s{2}[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]\s+child-1\b", ln) for ln in panel_rows):
            raise TestFailure(f"Missing live child-1 spinner in agents panel.\n{f.dump()}")
        trans_spinners.extend(frame_trans)
        panel_spinners.extend(frame_panel)
    if len(set(trans_spinners)) < 2 or len(set(panel_spinners)) < 2:
        raise TestFailure(
            f"Expected animated braille spinners on transcript ({trans_spinners!r}) and agents panel ({panel_spinners!r})"
        )

    # Turn 2: permission prompt
    s.submit("[SC:t4_03_perm]", settle=False)
    s.wait_for(r"allow once|1\b.*allow", ignore_case=True)
    perm_snap = s.grab_fast()
    perm_txt = perm_snap.plain_text().lower()
    if "1 waiting" not in perm_snap.plain_rows()[-1] or "allow always" not in perm_txt or "reject" not in perm_txt:
        raise TestFailure(f"Expected permission gate with '1 waiting', 'allow always', and 'reject'.\n{perm_snap.dump()}")
    time.sleep(0.65)
    s.keys("1", settle=False)
    s.wait_for("perm-turn-done", timeout=20.0)

    # Click finished subagent row to expand/collapse
    s1 = s.screen(full=True)
    if "PERM_OUT_SEARCH_TARGET" in s1.plain_text():
        raise TestFailure(f"Expected PERM_OUT_SEARCH_TARGET collapsed by default after permission allow.\n{s1.dump()}")
    pre_clicks = len(s1.find_rows(r"click to expand"))
    if pre_clicks < 2 or "⎿" in s1.plain_text():
        raise TestFailure(f"Expected >= 2 collapsed subagents with 'click to expand' and no '⎿'.\n{s1.dump()}")
    r_sub, l_sub = s1.find_row(r"^\s*✓\s+child-0\b")
    sub_col = max(2, substring_col(l_sub, "child-0") or 3)
    s.mouse("click", sub_col, r_sub)
    s_exp = s.screen(full=True)
    exp_rows = s_exp.plain_rows()
    if len(s_exp.find_rows(r"click to expand")) != pre_clicks - 1:
        raise TestFailure(f"Expected click to decrement 'click to expand' count from {pre_clicks}.\n{s_exp.dump()}")
    if "click to expand" in exp_rows[r_sub]:
        raise TestFailure(f"Expected 'click to expand' removed from clicked row {r_sub}.\n{s_exp.dump()}")
    if r_sub + 1 >= len(exp_rows) or "⎿" not in exp_rows[r_sub + 1] or "holding partial answer" not in exp_rows[r_sub + 1]:
        raise TestFailure(f"Clicking subagent row did not expand output at row {r_sub + 1}.\n{s_exp.dump()}")
    s.mouse("click", sub_col, r_sub)

    # Click collapsed permission-approved shell call to reveal/re-collapse output, then scroll away & return to tail
    s_col = s.screen(full=True)
    if len(s_col.find_rows(r"click to expand")) != pre_clicks or "click to expand" not in s_col.plain_rows()[r_sub] or "⎿" in s_col.plain_text():
        raise TestFailure(f"Second click did not collapse subagent output.\n{s_col.dump()}")
    r_sh, l_sh = s_col.find_row(r"^\s*✓\s+shell\b")
    sh_col = max(2, substring_col(l_sh, "shell") or 3)
    s.mouse("click", sh_col, r_sh)
    s_sh_exp = s.screen(full=True)
    if "PERM_OUT_SEARCH_TARGET" not in s_sh_exp.plain_text() or "⎿" not in s_sh_exp.plain_text():
        raise TestFailure(f"Clicking collapsed shell row did not expand PERM_OUT_SEARCH_TARGET.\n{s_sh_exp.dump()}")
    s.mouse("click", sh_col, r_sh)
    s_sh_fold = s.screen(full=True)
    if "PERM_OUT_SEARCH_TARGET" in s_sh_fold.plain_text() or "⎿" in s_sh_fold.plain_text():
        raise TestFailure(f"Second click did not collapse shell output.\n{s_sh_fold.dump()}")

    s.submit("::long 30", settle=False)
    s.wait_for("END-OF-LONG 30")
    s.keys("PageUp", settle=False)
    s.wait_for(r"↓\s+\d+\s+(?:more|rows below)")
    s.keys("End", settle=False)
    s.wait_for(r"↓\s+\d+\s+(?:more|rows below)", gone=True)
    if "END-OF-LONG 30" not in s.screen(full=True).plain_text():
        raise TestFailure("End did not return transcript to newest tail")


def _t4_04(ctx: TestContext) -> None:
    """Narrow/Short ASCII Monochrome Pair-Programming (42x15 -> 28x12 -> 80x24)."""
    s = ctx.new_session("t4_04")
    s.start(
        size="42x15",
        yolo=True,
        scenario=SCENARIO_PATH,
        files={f"f{i}.txt": f"v{i}\n" for i in range(3)},
        env={"NO_COLOR": "1", "PLASMA_GLYPHS": "ascii"},
    )
    pre = s.sample_frames(count=3, interval_s=0.18, ansi=True)
    for idx_w, wf in enumerate(pre):
        assert_no_color(wf.raw, f"T4-04 welcome[{idx_w}]")
        if any(ord(c) > 127 for c in wf.plain_text()):
            raise TestFailure(f"Non-ASCII char in T4-04 welcome[{idx_w}].\n{wf.dump()}")
    if len({welcome_orb_region(f) for f in pre}) < 2:
        raise TestFailure(f"Expected 8x4 ASCII orb to animate at 42x15.\n{pre[0].dump()}")
    orb_region_rows = [strip_ansi(ln) for ln in welcome_orb_region(pre[0]).splitlines()]
    orb_rows = [ln for ln in orb_region_rows if len(ln) >= 9 and any(c in ASCII_ORB_CHARS for c in ln[1:9])]
    if not (3 <= len(orb_rows) <= 4) or len(orb_region_rows) < 4:
        raise TestFailure(f"Expected 8x4 ASCII orb (3..4 active rows) in cols 1..9 at 42x15.\n{pre[0].dump()}")
    r_p, l_p = pre[0].find_row("plasma")
    if substring_col(l_p, "plasma") != 11:
        raise TestFailure(f"Expected 'plasma' at col 11 beside 8x4 orb, got {l_p!r}.\n{pre[0].dump()}")
    p_spans = _slice_spans(parse_ansi_lines(pre[0].rows[r_p])[0], 11, 17)
    if not any(sp.bold and txt.strip() for _, sp, txt in p_spans):
        raise TestFailure(f"Expected bold 'plasma' wordmark under NO_COLOR=1: {p_spans!r}.\n{pre[0].dump()}")

    s.submit(
        "Narrow monochrome prompt wrapping cleanly across forty two columns [SC:t4_04_turn]",
        settle=False,
    )
    s.wait_for(r"[|/\\-]\s+shell")
    s.wait_for(_ASCII_STRIP_WORDS_RX.pattern)
    live = s.sample_frames(count=5, interval_s=0.18, ansi=True)
    (s.work_dir / ".go_t404").write_text("1\n")
    s.wait_for("t404-done", timeout=20.0)

    todo_spinners: list[str] = []
    shell_spinners: list[str] = []
    strip_spinners: list[str] = []
    bold_counts: list[int] = []
    bold_sigs: list[tuple] = []
    for idx_f, f in enumerate(live):
        assert_no_color(f.raw, f"T4-04 live[{idx_f}]")
        if any(ord(c) > 127 for c in f.plain_text()):
            raise TestFailure(f"Non-ASCII char in T4-04 live[{idx_f}].\n{f.dump()}")
        cand_idx = None
        cand_match = None
        for idx, ln in enumerate(f.plain_rows()):
            if "Ascii work" in ln:
                ch = next((c for c in ln.lstrip() if c in ASCII_SPINNER), None)
                if ch:
                    todo_spinners.append(ch)
            if re.search(r"^\s*[|/\\-]\s+shell\b", ln):
                ch = next((c for c in ln.lstrip() if c in ASCII_SPINNER), None)
                if ch:
                    shell_spinners.append(ch)
            m = _ASCII_STRIP_WORDS_RX.match(ln)
            if m and cand_idx is None:
                cand_idx = idx
                cand_match = m
                strip_spinners.append(next(c for c in ln.lstrip() if c in ASCII_SPINNER))
        if cand_idx is None or cand_match is None:
            raise TestFailure(f"ASCII live activity strip with shimmer words not found in frame {idx_f}.\n{f.dump()}")
        spans = parse_ansi_lines(f.rows[cand_idx])[0]
        shim_spans = _slice_spans(spans, cand_match.start(1), cand_match.end(1))
        bold_band = tuple((off, txt) for off, sp, txt in shim_spans if sp.bold and txt.strip())
        bold_counts.append(len(bold_band))
        bold_sigs.append(bold_band)
    if len(set(todo_spinners)) < 2 or len(set(shell_spinners)) < 2 or len(set(strip_spinners)) < 2:
        raise TestFailure(
            f"Expected ASCII spinner animation across todo ({todo_spinners!r}), shell ({shell_spinners!r}), and strip ({strip_spinners!r})"
        )
    if sum(1 for b in bold_counts if b > 0) < 3 or len({b for b in bold_sigs if b}) < 2:
        raise TestFailure(f"Expected shifting bold shimmer under NO_COLOR=1 (counts={bold_counts!r}): {bold_sigs!r}")

    settled = s.screen(ansi=True, full=True)
    assert_no_color(settled.raw, "T4-04 settled")
    settled_rows = settled.plain_rows()
    if max(display_width(ln) for ln in settled_rows) > 42:
        raise TestFailure(f"Row exceeded 42 cols in settled 42x15 screen.\n{settled.dump()}")
    r_tbl_hdr, _ = settled.find_row(r"\|\s*Col1\s*\|\s*Col2\s*\|")
    r_tbl_b, _ = settled.find_row(r"\|\s*b\s*\|\s*ok\s*\|")
    mid_dividers = [ln for ln in settled_rows[r_tbl_hdr + 1 : r_tbl_b] if "+-" in ln]
    if len(mid_dividers) != 1:
        raise TestFailure(f"Expected exactly 1 ASCII table header divider between Col1 and b, got {mid_dividers!r}.\n{settled.dump()}")

    # Scroll up at 42x15 to verify wrapped prompt rail and collapsed summary with '>'
    saw_prompt = False
    saw_reads = False
    for _ in range(8):
        s_up = s.grab_fast()
        if not saw_prompt and s_up.find_rows(r"^\s*>\s+Narrow monochrome"):
            r_u, u_line = s_up.find_row(r"^\s*>\s+Narrow monochrome")
            if first_nonspace_col(u_line) != 1 or substring_col(u_line, "Narrow") != 3:
                raise TestFailure(f"ASCII wrapped prompt misaligned: {u_line!r}.\n{s_up.dump()}")
            for ln in s_up.plain_rows()[r_u + 1 :]:
                if not ln.strip():
                    break
                if first_nonspace_col(ln) != 3:
                    raise TestFailure(f"ASCII wrapped continuation drifted from col 3: {ln!r}.\n{s_up.dump()}")
            saw_prompt = True
        if not saw_reads and (hits := s_up.find_rows(r"^\s*\+\s+.*(?:read\s+3\s+files|called\s+todo)")):
            up_txt = s_up.plain_text()
            if "f0.txt" in up_txt or "t404_ok" in up_txt:
                raise TestFailure(f"Expected f0.txt and t404_ok hidden behind collapsed ASCII summary.\n{s_up.dump()}")
            _, sum_ln = hits[0]
            if re.search(r"\s{2}>\s*$", sum_ln):
                saw_reads = True
        if saw_prompt and saw_reads:
            break
        s.keys("PageUp", settle=False)
        time.sleep(0.1)
    if not (saw_prompt and saw_reads):
        raise TestFailure(f"Did not observe wrapped prompt ({saw_prompt}) and collapsed ASCII summary ({saw_reads}) via PageUp at 42x15")
    s.keys("End", settle=False)
    s.wait_for("t404-done")

    for sz in ("28x12", "80x24"):
        w_col = int(sz.split("x")[0])
        s.resize(sz, settle=False)
        time.sleep(0.2)
        if s.pane_info()["dead"]:
            raise TestFailure(f"Crashed on resize to {sz}")
        f = s.grab_fast(ansi=True)
        assert_no_color(f.raw, f"T4-04 resize {sz}")
        f_txt = f.plain_text()
        if any(ord(c) > 127 for c in f_txt):
            raise TestFailure(f"Non-ASCII char after resize to {sz}.\n{f.dump()}")
        if max(display_width(ln) for ln in f.plain_rows()) > w_col:
            raise TestFailure(f"Row exceeded {w_col} cols after resize to {sz}.\n{f.dump()}")
        if sz == "80x24":
            if "t404-done" not in f_txt or not re.search(r"^\s*\+\s+.*read\s+3\s+files\b.*>\s*$", f_txt, re.M) or "f0.txt" in f_txt:
                raise TestFailure(f"Expected t404-done and collapsed '+ ... read 3 files >' without f0.txt at 80x24.\n{f.dump()}")


def _t4_05(ctx: TestContext) -> None:
    """Wide Light-Terminal 256-Color Code Review (160x48)."""
    with LocalHttpServer() as http:
        s = ctx.new_session("t4_05")
        mcp_script = write_mock_mcp_server(s.drive_dir / "mock_mcp.py")
        cfg = "\n[web]\nallow_private = true\n" + mcp_config_toml(mcp_script, "mock")
        s.start(
            size="160x48",
            yolo=True,
            scenario=SCENARIO_PATH,
            config=cfg,
            files={"readme.md": "Line 1 OLD_TEXT\nLine 2\nLine 3\n"},
            env={"PLASMA_BACKGROUND": "light", "PLASMA_COLOR": "256"},
        )
        time.sleep(0.25)
        w = s.grab_fast(ansi=True)
        orb_w = welcome_orb_region(w)
        rep_w = inspect_sgr(w.raw)
        if (
            rep_w.has_truecolor()
            or not rep_w.has_256()
            or len(set(rep_w.c256_fgs)) < 3
            or not any(c in ORB_BLOCKS for c in orb_w)
            or "plasma" not in strip_ansi(orb_w)
        ):
            raise TestFailure(f"Expected 256-color (>=3 indices, zero TrueColor) orb + 'plasma' on light 160x48 welcome.\n{w.dump()}")

        # Start session before user ! shell command
        s.submit("::say start-review", settle=False)
        s.wait_for(r"^\s+start-review\s*$")
        s.keys("!", settle=False)
        time.sleep(0.1)
        s.submit("head -n 3 readme.md", settle=False)
        s.wait_for(r"^\s*⎿\s+Line 1 OLD_TEXT")

        s.submit(f"[SC:t4_05_review {http.url('/doc')}]", settle=False)
        s.wait_for("wide-review-done", timeout=20.0)
        snap = s.screen(ansi=True, full=True)
        rep_s = inspect_sgr(snap.raw)
        if rep_s.has_truecolor() or not rep_s.has_256():
            raise TestFailure("Expected 256-color (zero TrueColor) under PLASMA_COLOR=256")
        if "/doc" not in http.requests:
            raise TestFailure(f"Expected web_fetch to hit '/doc', got {http.requests!r}")
        txt = snap.plain_text()
        for hidden in ("MOCK_PING_LINE1", "DOC_LINE_1"):
            if hidden in txt:
                raise TestFailure(f"Expected {hidden!r} collapsed in compact mode.\n{snap.dump()}")
        if "NEW_TEXT" not in txt:
            raise TestFailure(f"Expected edit diff NEW_TEXT visible.\n{snap.dump()}")

        r_m, _ = snap.find_row(r"^\s*✓\s+mock\b")
        r_f, _ = snap.find_row(r"^\s*✓\s+fetch\b")
        r_r, _ = snap.find_row(r"^\s*✓\s+read\b.*readme\.md")
        r_e, _ = snap.find_row(r"^\s*✓\s+edit\b.*readme\.md")
        if not (r_f == r_m + 1 and r_r == r_f + 1 and r_e > r_r):
            raise TestFailure(f"Expected tight 1-line stacking of mock/fetch/read above edit: {(r_m, r_f, r_r, r_e)}.\n{snap.dump()}")

        _, lh1 = snap.find_row("Wide Review")
        _, lh2 = snap.find_row("Findings")
        _, lp = snap.find_row("Review prose")
        rail = substring_col(lp, "Review prose")
        if not (rail == substring_col(lh1, "Wide Review") == substring_col(lh2, "Findings")):
            raise TestFailure(f"Wide headings not aligned on left prose rail (rail={rail}).\n{snap.dump()}")
        if "━" not in lh1[lh1.index("Wide Review") + len("Wide Review") :] or "─" not in lh2[lh2.index("Findings") + len("Findings") :]:
            raise TestFailure(f"Expected trailing '━'/'─' rules on wide headings.\n{snap.dump()}")
        if display_width(lp) > 123:
            raise TestFailure(f"Prose line exceeded PROSE_WIDTH=120 + rail (width={display_width(lp)}): {lp!r}")
        diff_rows = snap.find_rows(r"^\s*[+-]\s+Line 1 (?:OLD|NEW)_TEXT")
        if len(diff_rows) < 2:
            raise TestFailure(f"Expected '-' and '+' diff lines for readme.md.\n{snap.dump()}")
        for _, dln in diff_rows:
            if first_nonspace_col(dln) != rail or substring_col(dln, "Line 1") != rail + 2:
                raise TestFailure(f"Diff rail misaligned (expected sign@{rail}, text@{rail + 2}): {dln!r}.\n{snap.dump()}")

        # Drag-select copies directly on release and emits copied / copy sent notice
        r_p, _ = snap.find_row("Review prose")
        s.mouse("drag", 5, r_p, to_col=40, to_row=r_p)
        s.wait_for(r"\b(copied|copy sent)\b", timeout=5.0)


def _t4_06(ctx: TestContext) -> None:
    """/home, HTTP 429 Retry Recovery, SIGHUP Relaunch & /new."""
    s = ctx.new_session("t4_06")
    s.start(
        size="100x30",
        yolo=True,
        scenario=SCENARIO_PATH,
        files={f"f{i}.txt": f"f{i}\n" for i in range(3)},
        env={"COLORTERM": "truecolor"},
    )
    pre = s.sample_frames(count=2, interval_s=0.2, ansi=True)
    orb0 = welcome_orb_region(pre[0])
    if (
        orb0 == welcome_orb_region(pre[1])
        or not any(c in ORB_BLOCKS for c in orb0)
        or "plasma" not in strip_ansi(orb0)
    ):
        raise TestFailure(f"Orb not rendering/animating initially.\n{pre[0].dump()}")

    # Turn 1
    s.submit("[SC:t4_06_turn1]", settle=False)
    s.wait_for("turn1-complete", timeout=20.0)

    # /home hides orb & lists recent session
    s.submit("/home", settle=False)
    s.wait_for("recent", ignore_case=True)
    home_snap = s.grab_fast()
    if "no sessions yet" in home_snap.plain_text().lower():
        raise TestFailure(f"Expected Turn 1 session listed under /home recent.\n{home_snap.dump()}")
    for idx, ln in enumerate(home_snap.plain_rows()):
        norm_ln = normalize_caret(ln)
        if any(c in HALF_BLOCKS or c == "∘" for c in norm_ln):
            raise TestFailure(f"Orb debris remained inside /home at row {idx}: {ln!r}.\n{home_snap.dump()}")
    s.keys("Escape", settle=False)
    s.wait_for("turn1-complete")

    # Turn 2: HTTP 429 retry recovery
    s.submit("::err 429 1 times=1", settle=False)
    s.wait_for("retrying", ignore_case=True, timeout=10.0)
    s.wait_for("recovered after 1 failure", timeout=15.0)

    # SIGHUP relaunch --continue
    s.tui("close-terminal")
    s.tui("relaunch", cont=True)
    s.wait_for("recovered after 1 failure", timeout=15.0)
    reopened = s.screen(full=True)
    if any(c in ORB_BLOCKS for c in reopened.plain_text()):
        raise TestFailure(f"Welcome orb rendered on non-empty reopened session.\n{reopened.dump()}")
    if not reopened.find_rows(r"^\s*✓\s+read\s+3\s+files.*▸") or "f0.txt" in reopened.plain_text():
        raise TestFailure(f"Expected collapsed '✓ read 3 files ... ▸' without f0.txt across relaunch.\n{reopened.dump()}")

    # /new restarts animated 14x7 orb
    s.submit("/new", settle=False)
    s.wait_for("/ commands", timeout=5.0)
    resumed = s.sample_frames(count=4, interval_s=0.20, ansi=True)
    orb_res = welcome_orb_region(resumed[0])
    _, wr = resumed[0].find_row("plasma")
    if (
        not (4 <= len([ln for ln in resumed[0].plain_rows() if any(c in ORB_BLOCKS for c in ln)]) <= 7)
        or (substring_col(wr, "plasma") or 0) < 16
        or len({welcome_orb_region(f) for f in resumed}) < 2
        or not inspect_sgr(orb_res).has_truecolor()
    ):
        raise TestFailure(f"/new did not restart animated TrueColor 14x7 welcome orb.\n{resumed[0].dump()}")


TESTS: list[TestCase] = [
    TestCase("T4-01", 4, "E1+E2+E3+E4+E5", "Full-Stack Bug Fix Workflow", _t4_01),
    TestCase("T4-02", 4, "E1+E2+E3+E5+E6", "Interactive Inline Shell + Code Edit", _t4_02),
    TestCase("T4-03", 4, "E2+E3+E4+E5", "Subagent Audit + Permission Gate + Click Expand & Scroll Return", _t4_03),
    TestCase("T4-04", 4, "E1+E2+E3+E4+E5+E6", "Narrow/Short ASCII Monochrome Pair-Programming", _t4_04),
    TestCase("T4-05", 4, "E1+E2+E3+E5+E6", "Wide Light-Terminal 256-Color Code Review", _t4_05),
    TestCase("T4-06", 4, "E1+E2+E3+E4+E5+E6", "/home, HTTP 429 Retry, SIGHUP Relaunch & /new", _t4_06),
]
