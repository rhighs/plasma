"""Tier 2 Boundary & Corner Cases (30 cases: T2-E1-01 .. T2-E6-05)."""

from __future__ import annotations

import json
import re
import time
from pathlib import Path

from .harness import (
    ASCII_ORB_CHARS,
    BRAILLE_SPINNER,
    HALF_BLOCKS,
    MONO_ORB_BLOCKS,
    ORB_BLOCKS,
    TestCase,
    TestContext,
    TestFailure,
    assert_no_color,
    display_width,
    first_nonspace_col,
    inspect_sgr,
    line_sets_bg,
    normalize_caret,
    parse_ansi_lines,
    run_pty_dumb,
    strip_ansi,
    substring_col,
    welcome_orb_region,
)

SCENARIO_PATH = Path(__file__).resolve().parent / "scenarios.py"


def _t2_e1_01(ctx: TestContext) -> None:
    """Empty unlabeled fence (no header, 1 body row) and empty python fence (header + 1 body row)."""
    s = ctx.new_session("t2e101")
    s.start(size="80x24", scenario=SCENARIO_PATH, env={"COLORTERM": "truecolor"})
    s.submit("[SC:fences_empty]", settle=False)
    s.wait_for("fences-empty-done")
    snap = s.screen(ansi=True, full=True)
    rows = snap.plain_rows()
    ansi_lines = parse_ansi_lines(snap.raw)[1:]  # skip header line

    def row_has_bg(idx: int) -> bool:
        has_span_bg = idx < len(ansi_lines) and any(sp.bg is not None for sp in ansi_lines[idx])
        has_line_bg = idx < len(snap.rows) and line_sets_bg(snap.rows[idx])
        return has_span_bg or has_line_bg

    r_py, _ = snap.find_row("python")
    if r_py < 3:
        raise TestFailure(f"Unexpected row layout for empty fences.\n{snap.dump()}")
    if row_has_bg(r_py - 3) or rows[r_py - 3].strip() != "":
        raise TestFailure(f"Expected blank non-panel separator above unlabeled fence.\n{snap.dump()}")
    if rows[r_py - 2].strip() != "" or not row_has_bg(r_py - 2):
        raise TestFailure(f"Unlabeled empty fence should have 1 empty panel-bg row and no header.\n{snap.dump()}")
    if row_has_bg(r_py - 1) or rows[r_py - 1].strip() != "":
        raise TestFailure(f"Expected blank non-panel gap between unlabeled and python fences.\n{snap.dump()}")
    if not row_has_bg(r_py):
        raise TestFailure(f"Expected panel-bg on python header row.\n{snap.dump()}")
    if not row_has_bg(r_py + 1):
        raise TestFailure(f"Expected 1 panel-bg row below python header.\n{snap.dump()}")
    if row_has_bg(r_py + 2) or rows[r_py + 2].strip() != "":
        raise TestFailure(f"Expected no extra bottom padding row in python empty fence.\n{snap.dump()}")


def _t2_e1_02(ctx: TestContext) -> None:
    """Long code line inside fence at 50x24 does not wrap and shows overflow '→'."""
    s = ctx.new_session("t2e102")
    s.start(size="50x24", scenario=SCENARIO_PATH)
    s.submit("[SC:fence_long]", settle=False)
    s.wait_for("very_long_identifier_name")
    snap = s.screen(full=True)
    r_code, line = snap.find_row("very_long_identifier_name")
    if "→" not in line or display_width(line) > 50:
        raise TestFailure(f"Expected clipped overflow indicator '→' <=50 cols: {line!r}.\n{snap.dump()}")
    rows = snap.plain_rows()
    if "without_wrapping" in snap.plain_text() or "without_wrapping" in rows[r_code + 1]:
        raise TestFailure(f"Code fence line wrapped or failed to clip.\n{snap.dump()}")


def _t2_e1_03(ctx: TestContext) -> None:
    """Narrow table at 40x16 renders cleanly <= 40 cols with header divider only."""
    s = ctx.new_session("t2e103")
    s.start(size="40x16", scenario=SCENARIO_PATH)
    s.submit("[SC:table_narrow]", settle=False)
    s.wait_for("row2_c")
    snap = s.screen(full=True)
    rows = snap.plain_rows()
    for i, ln in enumerate(rows):
        if display_width(ln) > 40:
            raise TestFailure(f"Row {i} exceeded 40 cols (w={display_width(ln)}): {ln!r}")
    r_hdr, _ = snap.find_row("ColA")
    r_end, _ = snap.find_row("row2_c")
    if r_end - r_hdr < 4:
        raise TestFailure(f"Expected wrapped table rows between header and final row ({r_hdr}..{r_end}).\n{snap.dump()}")
    dividers = [ln for ln in rows[r_hdr : r_end + 2] if "├" in ln]
    if len(dividers) != 1:
        raise TestFailure(f"Expected 1 header divider in narrow table, got {len(dividers)}.\n{snap.dump()}")
    if not any("╰" in ln and "╯" in ln for ln in rows[r_end:]):
        raise TestFailure(f"Expected bottom table border below row2_c.\n{snap.dump()}")


def _t2_e1_04(ctx: TestContext) -> None:
    """Short 80x12 terminal keeps transcript, composer, and status visible without overlap."""
    s = ctx.new_session("t2e104")
    s.start(size="80x12")
    s.submit("::long 15", settle=False)
    s.wait_for("END-OF-LONG 15")
    snap = s.screen(full=True)
    rows = snap.plain_rows()
    if len(rows) != 12:
        raise TestFailure(f"Expected 12 rows at 80x12, got {len(rows)}.\n{snap.dump()}")
    r_end, _ = snap.find_row("END-OF-LONG 15")
    if r_end >= len(rows) - 4:
        raise TestFailure(f"Transcript end overlapped composer area (r_end={r_end}).\n{snap.dump()}")
    if "╭" not in rows[-4] or "│" not in rows[-3] or "›" not in rows[-3] or "╰" not in rows[-2]:
        raise TestFailure(f"Composer box malformed/missing in rows[-4:-1]: {rows[-4:-1]!r}.\n{snap.dump()}")
    if "replay/alpha" not in rows[-1]:
        raise TestFailure(f"Status bar missing model in rows[-1]: {rows[-1]!r}.\n{snap.dump()}")


def _t2_e1_05(ctx: TestContext) -> None:
    """Mixed ToolRun stays expanded around edit diff; pure quiet run collapses via ▸ and toggles with click/Ctrl+O."""
    s = ctx.new_session("t2e105")
    s.start(
        size="100x44",
        yolo=True,
        scenario=SCENARIO_PATH,
        files={"a.txt": "x\n", "b.txt": "b\n", "c.txt": "c\n"},
    )
    # Part 1: Mixed ToolRun containing edit diff remains expanded (not folded behind ▸)
    s.submit("[SC:mixed_run]", settle=False)
    s.wait_for("mixed-run")
    snap = s.screen(full=True)
    txt = snap.plain_text()
    if "▸" in txt or "✗" in txt:
        raise TestFailure(f"Mixed diff ToolRun should stay expanded without '▸' or '✗'.\n{snap.dump()}")
    rows = snap.plain_rows()
    r_a = next(i for i, ln in enumerate(rows) if re.search(r"read\b.*a\.txt", ln))
    r_b1 = next(i for i, ln in enumerate(rows[r_a + 1 :], r_a + 1) if re.search(r"read\b.*b\.txt", ln))
    r_edit = next(i for i, ln in enumerate(rows[r_b1 + 1 :], r_b1 + 1) if re.search(r"edit\b.*a\.txt", ln))
    r_c = next(i for i, ln in enumerate(rows[r_edit + 1 :], r_edit + 1) if re.search(r"read\b.*c\.txt", ln))
    r_b2 = next(i for i, ln in enumerate(rows[r_c + 1 :], r_c + 1) if re.search(r"read\b.*b\.txt", ln))
    if r_b1 - r_a != 1:
        raise TestFailure(f"Leading reads not tightly stacked: {r_a}, {r_b1}.\n{snap.dump()}")
    if r_edit - r_b1 != 2 or rows[r_b1 + 1].strip() != "":
        raise TestFailure(f"Expected single blank separator before edit: {r_b1}..{r_edit}.\n{snap.dump()}")
    if "✓" not in rows[r_edit] or "+1" not in rows[r_edit] or "−1" not in rows[r_edit]:
        raise TestFailure(f"Expected '✓ edit a.txt +1 −1' summary on edit row: {rows[r_edit]!r}.\n{snap.dump()}")
    if r_c - r_edit < 4 or rows[r_c - 1].strip() != "":
        raise TestFailure(f"Expected diff rows and blank separator after edit: {r_edit}..{r_c}.\n{snap.dump()}")
    diff_slice = rows[r_edit + 1 : r_c - 1]
    if not any(re.search(r"^\s+-\s+x\s*$", ln) for ln in diff_slice) or not any(
        re.search(r"^\s+\+\s+y\s*$", ln) for ln in diff_slice
    ):
        raise TestFailure(f"Expected '- x' / '+ y' diff rows under edit: {diff_slice!r}.\n{snap.dump()}")
    if r_b2 - r_c != 1:
        raise TestFailure(f"Trailing reads not tightly stacked: {r_c}, {r_b2}.\n{snap.dump()}")
    if "⎿" in "\n".join(rows[r_a : r_b2 + 1]):
        raise TestFailure(f"Reads in mixed run should remain 1-line compact without '⎿'.\n{snap.dump()}")

    # Part 2: Pure quiet heterogeneous run (read + shell + read) collapses behind ▸ and toggles cleanly
    plan_json = json.dumps(
        [[
            {"op": "tool", "name": "read", "args": {"path": "a.txt"}},
            {"op": "tool", "name": "shell", "args": {"command": 'printf "QUIET_%s\\n" PLAN_OUT'}},
            {"op": "tool", "name": "read", "args": {"path": "b.txt"}},
        ]],
        separators=(",", ":"),
    )
    s.submit(f"::plan {plan_json}", settle=False)
    s.wait_for("plan finished")
    pre_q = s.screen(full=True)
    r_sum, _ = pre_q.find_row(r"▸")
    if "QUIET_PLAN_OUT" in pre_q.plain_text():
        raise TestFailure(f"Quiet shell output leaked before expansion.\n{pre_q.dump()}")

    # Click ▸ -> opens summary item (`▾`) with 1-line stacked calls (still no body output)
    s.mouse("click", 2, r_sum)
    exp = s.screen(full=True)
    exp_rows = exp.plain_rows()
    if "▾" not in exp_rows[r_sum] or "QUIET_PLAN_OUT" in exp.plain_text():
        raise TestFailure(f"Expected '▾' with hidden shell body after clicking summary.\n{exp.dump()}")
    q_a = next(i for i, ln in enumerate(exp_rows[r_sum + 1 :], r_sum + 1) if re.search(r"read\b.*a\.txt", ln))
    q_sh = next(i for i, ln in enumerate(exp_rows[q_a + 1 :], q_a + 1) if re.search(r"shell\b.*printf", ln))
    q_b = next(i for i, ln in enumerate(exp_rows[q_sh + 1 :], q_sh + 1) if re.search(r"read\b.*b\.txt", ln))
    if q_a - r_sum != 1 or q_sh - q_a != 1 or q_b - q_sh != 1:
        raise TestFailure(f"Expanded quiet heterogeneous calls not stacked tightly: {r_sum}, {q_a}, {q_sh}, {q_b}.\n{exp.dump()}")

    # Ctrl+O -> expands all call bodies (`QUIET_PLAN_OUT` and `⎿` become visible)
    s.keys("ctrl+o")
    body = s.screen(full=True)
    body_txt = body.plain_text()
    if "QUIET_PLAN_OUT" not in body_txt or "⎿" not in body_txt:
        raise TestFailure(f"Expected 'QUIET_PLAN_OUT' and '⎿' visible after Ctrl+O.\n{body.dump()}")

    # Second Ctrl+O -> folds call bodies back while keeping clicked open_items item open (`▾`)
    s.keys("ctrl+o")
    recol = s.screen(full=True)
    recol_txt = recol.plain_text()
    if "QUIET_PLAN_OUT" in recol_txt or "⎿" in recol_txt:
        raise TestFailure(f"Expected shell body re-collapsed after second Ctrl+O.\n{recol.dump()}")
    if "▾" not in recol.plain_rows()[r_sum]:
        raise TestFailure(f"Expected clicked open_items group to remain '▾' after Ctrl+O off.\n{recol.dump()}")


def _t2_e2_01(ctx: TestContext) -> None:
    """40x16 narrow terminal keeps wrapped user prompt, H1, prose, and H2 on unified left rail."""
    s = ctx.new_session("t2e201")
    s.start(size="40x16", scenario=SCENARIO_PATH)
    s.submit(
        "Narrow wrap alignment check with enough words to span three lines inside forty columns",
        settle=False,
    )
    s.wait_for(r"ok#\d+")
    snap1 = s.screen(full=True)
    r0, l0 = snap1.find_row(r"✦\s+Narrow")
    rail = substring_col(l0, "Narrow")
    rows1 = snap1.plain_rows()
    cont = []
    for ln in rows1[r0 + 1 :]:
        if not ln.strip() or "ok#1" in ln:
            break
        cont.append(ln)
        if first_nonspace_col(ln) != rail:
            raise TestFailure(f"Narrow wrapped prompt drifted from col {rail}: {ln!r}.\n{snap1.dump()}")
    if len(cont) < 2:
        raise TestFailure(f"Expected >=2 wrapped prompt continuation lines at 40 cols, got {len(cont)}.\n{snap1.dump()}")

    s.submit("[SC:headings_narrow]", settle=False)
    s.wait_for("H2 Narrow")
    snap2 = s.screen(full=True)
    _, lh1 = snap2.find_row("H1 Narrow")
    _, lp = snap2.find_row("Prose line")
    _, lh2 = snap2.find_row("H2 Narrow")
    if not (substring_col(lh1, "H1 Narrow") == substring_col(lp, "Prose line") == substring_col(lh2, "H2 Narrow") == rail):
        raise TestFailure(f"Headings/prose misaligned at 40x16 (rail={rail}).\n{snap2.dump()}")
    if "━" not in lh1[lh1.index("H1 Narrow") :] or "─" not in lh2[lh2.index("H2 Narrow") :]:
        raise TestFailure(f"Expected trailing rules on H1/H2 at 40x16.\n{snap2.dump()}")


def _t2_e2_02(ctx: TestContext) -> None:
    """160x48 wide terminal left-aligns H1/H2 on prose rail (never centered)."""
    s = ctx.new_session("t2e202")
    s.start(size="160x48", scenario=SCENARIO_PATH)
    s.submit("[SC:headings_wide]", settle=False)
    s.wait_for("Wide H2")
    snap = s.screen(full=True)
    _, lh1 = snap.find_row("Wide H1")
    _, lp = snap.find_row("Wide prose paragraph")
    _, lh2 = snap.find_row("Wide H2")
    c1 = substring_col(lh1, "Wide H1")
    cp = substring_col(lp, "Wide prose")
    c2 = substring_col(lh2, "Wide H2")
    if not (c1 == cp == c2) or c1 is None or c1 > 10:
        raise TestFailure(f"Wide headings not left-aligned on prose rail: c1={c1}, cp={cp}, c2={c2}.\n{snap.dump()}")
    if "━" in lh1[: lh1.index("Wide H1")] or "─" in lh2[: lh2.index("Wide H2")]:
        raise TestFailure(f"Wide headings have leading rule chars.\n{snap.dump()}")


def _t2_e2_03(ctx: TestContext) -> None:
    """40x20 overlong heading wraps left-aligned on prose rail with full rule below."""
    s = ctx.new_session("t2e203")
    s.start(size="40x20", scenario=SCENARIO_PATH)
    s.submit("[SC:heading_long]", settle=False)
    s.wait_for("By Far")
    snap = s.screen(full=True)
    r1, l1 = snap.find_row("This Heading")
    r2, l2 = snap.find_row("By Far")
    c1 = substring_col(l1, "This Heading")
    c2 = substring_col(l2, "By Far")
    if c1 != c2 or c1 is None or c1 == 0:
        raise TestFailure(f"Wrapped heading lines misaligned: c1={c1}, c2={c2}.\n{snap.dump()}")
    if "━" in l1 or "━" in l2:
        raise TestFailure(f"Wrapped heading lines should not have side rules: {l1!r} / {l2!r}")
    rows = snap.plain_rows()
    if "━" not in rows[r2 + 1]:
        raise TestFailure(f"Expected trailing rule line below wrapped heading.\n{snap.dump()}")


def _t2_e2_04(ctx: TestContext) -> None:
    """40x20 CJK + emoji wrapped user prompt keeps hanging indent without splitting graphemes."""
    s = ctx.new_session("t2e204")
    s.start(size="40x20")
    s.submit("日本語のテストプロンプト 🚀✨ wrapping across narrow columns cleanly", settle=False)
    s.wait_for(r"ok#\d+")
    snap = s.screen(full=True)
    txt = snap.plain_text()
    if "\ufffd" in txt:
        raise TestFailure(f"Found replacement char U+FFFD in CJK/emoji wrap.\n{snap.dump()}")
    r0, l0 = snap.find_row(r"✦\s+日本語")
    rail = substring_col(l0, "日本語")
    rows = snap.plain_rows()
    cont = []
    for ln in rows[r0 + 1 :]:
        if not ln.strip() or "ok#1" in ln:
            break
        cont.append(ln)
    if not cont:
        raise TestFailure(f"Expected wrapped continuation lines at 40 cols.\n{snap.dump()}")
    for ln in cont:
        if first_nonspace_col(ln) != rail:
            raise TestFailure(f"CJK/emoji wrapped line misaligned: expected {rail}, got {first_nonspace_col(ln)} in {ln!r}.\n{snap.dump()}")


def _t2_e2_05(ctx: TestContext) -> None:
    """Unified left rail across failed tool, auth error, and reads at 40x24 and 160x48."""
    for size in ("40x24", "160x48"):
        s = ctx.new_session(f"t2e205_{size}")
        s.start(size=size, yolo=True, files={"f0.txt": "0\n", "f1.txt": "1\n"})
        s.submit("::shell exit 7", settle=False)
        s.wait_for("shell finished")
        s.submit("::reads 2", settle=False)
        s.wait_for("2 reads done")
        s.submit("::err 401", settle=False)
        s.wait_for(r"turn failed", ignore_case=True)
        snap = s.screen(full=True)
        _, u_line = snap.find_row(r"✦\s+::reads")
        _, p_line = snap.find_row("2 reads done")
        c_u = substring_col(u_line, "::reads")
        c_p = substring_col(p_line, "2 reads done")
        if not (c_u == c_p == 3):
            raise TestFailure(f"Rail mismatch at {size}: user={c_u}, prose={c_p}.\n{snap.dump()}")

        # Failed shell call: '✗' at col 1, 'shell' text at c_u (col 3)
        _, sh_line = snap.find_row(r"✗\s+shell\b.*exit 7")
        if first_nonspace_col(sh_line) != 1 or substring_col(sh_line, "shell") != c_u:
            raise TestFailure(
                f"Failed shell row misaligned at {size} (expected ✗@1, shell@{c_u}): {sh_line!r}.\n{snap.dump()}"
            )

        # 401 error block: '✗' header at col 1, error message & 'turn failed' body at c_u (col 3)
        _, err_hdr = snap.find_row(r"✗\s+.*401")
        err_text_col = substring_col(err_hdr, err_hdr.lstrip()[2:].lstrip()[:4]) if len(err_hdr.lstrip()) > 2 else None
        if first_nonspace_col(err_hdr) != 1 or err_text_col != c_u:
            raise TestFailure(
                f"401 error header misaligned at {size} (expected ✗@1, text@{c_u}, got {err_text_col}): {err_hdr!r}.\n{snap.dump()}"
            )
        r_tf, tf_line = snap.find_row(r"turn failed")
        if substring_col(tf_line, "turn failed") != c_u:
            raise TestFailure(
                f"'turn failed' misaligned at {size} (expected @{c_u}): {tf_line!r}.\n{snap.dump()}"
            )
        next_row = snap.plain_rows()[r_tf + 1] if r_tf + 1 < len(snap.plain_rows()) else ""
        if next_row.strip() and "401" in next_row and first_nonspace_col(next_row) != c_u:
            raise TestFailure(
                f"Wrapped 'turn failed' continuation misaligned at {size} (expected @{c_u}): {next_row!r}.\n{snap.dump()}"
            )
        s.stop()


def _t2_e3_01(ctx: TestContext) -> None:
    """User-entered '!' shell output remains visible in default compact mode."""
    s = ctx.new_session("t2e301")
    s.start(size="100x30")
    s.submit("::say session-init", settle=False)
    s.wait_for(r"^\s+session-init\s*$")
    s.keys("!", settle=False)
    time.sleep(0.1)
    s.submit('printf "USER_SHELL_OUT_1\\nUSER_SHELL_OUT_2\\n"', settle=False)
    s.wait_for(r"⎿\s+USER_SHELL_OUT_1")
    snap = s.screen(full=True)
    r_out1, _ = snap.find_row(r"^\s*⎿\s+USER_SHELL_OUT_1\s*$")
    r_out2, _ = snap.find_row(r"^\s+USER_SHELL_OUT_2\s*$")
    if r_out2 != r_out1 + 1:
        raise TestFailure(f"Expected USER_SHELL_OUT_2 right below USER_SHELL_OUT_1 ({r_out1}, {r_out2}).\n{snap.dump()}")


def _t2_e3_02(ctx: TestContext) -> None:
    """File diffs (edit) remain visible in default compact mode."""
    s = ctx.new_session("t2e302")
    s.start(size="100x30", yolo=True, files={"hello.txt": "foo\n"})
    s.submit("::edit hello.txt foo bar", settle=False)
    s.wait_for("edit finished")
    snap = s.screen(full=True)
    txt = snap.plain_text()
    if "✗" in txt:
        raise TestFailure(f"Unexpected error marker '✗' in edit diff.\n{snap.dump()}")
    r_edit, _ = snap.find_row(r"✓\s+edit\b.*hello\.txt")
    r_minus, _ = snap.find_row(r"^\s+-\s+foo\s*$")
    r_plus, _ = snap.find_row(r"^\s+\+\s+bar\s*$")
    if not (r_edit < r_minus < r_plus):
        raise TestFailure(f"Edit diff rows out of order: {r_edit}, {r_minus}, {r_plus}.\n{snap.dump()}")


def _t2_e3_03(ctx: TestContext) -> None:
    """Non-zero exit and error diagnostics remain visible in default compact mode."""
    s = ctx.new_session("t2e303")
    s.start(size="100x30", yolo=True)
    s.submit('::shell echo "ERR_DIAG_LINE" >&2; exit 2', settle=False)
    s.wait_for("shell finished")
    snap = s.screen(full=True)
    r_err, _ = snap.find_row(r"✗\s+shell\b.*\bexit 2\b")
    r_diag, diag_ln = snap.find_row(r"^\s+ERR_DIAG_LINE\s*$")
    if r_diag != r_err + 1 or first_nonspace_col(diag_ln) != 3:
        raise TestFailure(
            f"Expected stderr diagnostic at col 3 directly below failed shell row ({r_err}, {r_diag}): {diag_ln!r}.\n{snap.dump()}"
        )


def _t2_e3_04(ctx: TestContext) -> None:
    """Narrow 52x24 clipped compact header preserves 'no matches' fact tag."""
    s = ctx.new_session("t2e304")
    s.start(size="52x24", yolo=True, files={"a.txt": "hello\n"})
    s.submit('::tool grep {"pattern":"NONEXISTENT_XYZ_TOKEN_LONG_PATH_CLIP","path":"."}', settle=False)
    s.wait_for("grep finished")
    snap = s.screen(full=True)
    _, grep_ln = snap.find_row(r"✓\s+grep\b.*no matches")
    if display_width(grep_ln) > 52 or "→" not in grep_ln:
        raise TestFailure(f"Expected clipped <=52-col grep header with '→' and 'no matches': {grep_ln!r}.\n{snap.dump()}")


def _t2_e3_05(ctx: TestContext) -> None:
    """Inline Ctrl+O emits status notice, keeps committed scrollback collapsed, expands uncommitted."""
    s = ctx.new_session("t2e305")
    s.start(size="100x30", inline=True, yolo=True, scenario=SCENARIO_PATH)
    s.submit("[SC:shell_clean COMMITTED_HIDDEN]", settle=False)
    s.wait_for("shell-clean-done", history=True)
    s.submit("::say filler_commit", settle=False)
    s.wait_for(r"^\s+filler_commit\s*$", history=True)
    s.keys("ctrl+o")
    snap_notice = s.screen(scrollback=True, full=True)
    # Committed shell call in scrollback stays collapsed
    if "COMMITTED_HIDDEN_1" in snap_notice.plain_text():
        raise TestFailure(f"Committed inline shell call should remain collapsed after Ctrl+O.\n{snap_notice.dump()}")
    if not re.search(r"expand|inline|ctrl\+o|already|new|future|uncommitted", snap_notice.plain_text(), re.I):
        raise TestFailure(f"Expected inline Ctrl+O status notice.\n{snap_notice.dump()}")

    s.submit("[SC:shell_clean UNCOMMITTED_SHOWN]", settle=False)
    s.wait_for("UNCOMMITTED_SHOWN_1", history=True)
    s.wait_for("UNCOMMITTED_SHOWN_2", history=True)
    snap_after = s.screen(scrollback=True, full=True)
    after_txt = snap_after.plain_text()
    if "COMMITTED_HIDDEN_1" in after_txt:
        raise TestFailure(f"Committed inline shell call expanded unexpectedly.\n{snap_after.dump()}")
    if "UNCOMMITTED_SHOWN_1" not in after_txt or "UNCOMMITTED_SHOWN_2" not in after_txt or "⎿" not in after_txt:
        raise TestFailure(f"Expected uncommitted inline shell output expanded.\n{snap_after.dump()}")
    if after_txt.count("shell-clean-done") < 2:
        raise TestFailure(f"Expected second turn 'shell-clean-done' settled.\n{snap_after.dump()}")


def _t2_e4_01(ctx: TestContext) -> None:
    """2 concurrent running shell calls + in_progress todo + activity strip animate together."""
    s = ctx.new_session("t2e401")
    s.start(size="120x36", yolo=True, scenario=SCENARIO_PATH, env={"COLORTERM": "truecolor"})
    s.submit("[SC:concurrent_spin]", settle=False)
    s.wait_for(r"[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]\s+shell")
    frames = s.sample_frames(count=5, interval_s=0.10, ansi=True)
    (s.work_dir / ".go_conc").write_text("1\n")
    s.wait_for(r"esc to interrupt")
    s.provider("release", "conc", sticky=True)
    s.wait_for("conc-done")

    todo_g, sh0_g, sh1_g, strip_g = [], [], [], []
    for f in frames:
        rows = f.plain_rows()
        frame_sh = []
        for ln in rows:
            if "Concurrent task" in ln:
                g = next((c for c in ln if c in BRAILLE_SPINNER), None)
                if g:
                    todo_g.append(g)
            if re.search(r"\bshell\b", ln) and "✦" not in ln:
                g = next((c for c in ln if c in BRAILLE_SPINNER), None)
                if g:
                    frame_sh.append(g)
            if ("esc" in ln.lower() or "working" in ln.lower()) and any(c in BRAILLE_SPINNER for c in ln):
                strip_g.append(next(c for c in ln if c in BRAILLE_SPINNER))
        if len(frame_sh) == 2:
            sh0_g.append(frame_sh[0])
            sh1_g.append(frame_sh[1])
    if len(set(todo_g)) < 2 or len(set(sh0_g)) < 2 or len(set(sh1_g)) < 2 or len(set(strip_g)) < 2:
        raise TestFailure(
            f"Expected concurrent animation: todo={todo_g!r}, sh0={sh0_g!r}, sh1={sh1_g!r}, strip={strip_g!r}"
        )


def _t2_e4_02(ctx: TestContext) -> None:
    """Settling removes activity strip and yields 100% byte-identical ANSI frames."""
    s = ctx.new_session("t2e402")
    s.start(size="120x36", yolo=True)
    s.submit("::shell while [ ! -f .go42 ]; do sleep 0.05; done; echo done42", settle=False)
    s.wait_for(r"[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]\s+shell")
    run_f = s.grab_fast(ansi=False)
    if not any(ch in BRAILLE_SPINNER for ch in run_f.plain_text()):
        raise TestFailure(f"Expected braille spinner while shell runs.\n{run_f.dump()}")
    (s.work_dir / ".go42").write_text("1\n")
    s.wait_for("shell finished")
    time.sleep(0.25)
    f1 = s.grab_fast(ansi=True)
    time.sleep(0.6)
    f2 = s.grab_fast(ansi=True)
    if "✓" not in f1.plain_text():
        raise TestFailure(f"Expected '✓' after settle.\n{f1.dump()}")
    if any(ch in BRAILLE_SPINNER for ch in f1.plain_text()):
        raise TestFailure(f"Found lingering spinner after settle.\n{f1.dump()}")
    if "esc to interrupt" in f1.plain_text().lower():
        raise TestFailure(f"Activity strip 'esc to interrupt' remained after settle.\n{f1.dump()}")
    # Normalize the intentional ~500ms composer caret blink ('█' vs ' ') while asserting zero other redraws
    n1 = normalize_caret(f1.raw)
    n2 = normalize_caret(f2.raw)
    if n1 != n2:
        raise TestFailure("Settled frames 600ms apart had non-caret redraw differences")


def _t2_e4_03(ctx: TestContext) -> None:
    """Permission wait state in activity strip (TrueColor and NO_COLOR=1)."""
    for label, env in (("truecolor", {"COLORTERM": "truecolor"}), ("nocolor", {"NO_COLOR": "1"})):
        s = ctx.new_session(f"t2e403_{label}")
        s.start(size="120x36", yolo=False, env=env)
        s.submit("::shell echo perm-check", settle=False)
        s.wait_for(r"allow once|1\b.*allow", ignore_case=True)
        # Wait past the 500ms input-guard hold window while capturing state
        time.sleep(0.65)
        snap = s.grab_fast(ansi=True)
        if label == "nocolor":
            assert_no_color(snap.raw, "T2-E4-03 NO_COLOR permission wait")
        else:
            if not inspect_sgr(snap.raw).has_truecolor():
                raise TestFailure(f"Expected TrueColor SGR codes in permission wait.\n{snap.dump()}")
        rows = snap.plain_rows()
        if "1 waiting" not in rows[-1]:
            raise TestFailure(f"Expected '1 waiting' in status bar ({label}): {rows[-1]!r}.\n{snap.dump()}")
        if "allow once" not in snap.plain_text().lower():
            raise TestFailure(f"Expected 'allow once' prompt ({label}).\n{snap.dump()}")
        if not any(any(ch in BRAILLE_SPINNER for ch in ln) and "esc to interrupt" in ln.lower() for ln in rows):
            raise TestFailure(f"Expected live spinner + 'esc to interrupt' activity strip ({label}).\n{snap.dump()}")
        s.keys("1", settle=False)
        s.wait_for("shell finished")
        s.stop()


def _t2_e4_04(ctx: TestContext) -> None:
    """Narrow 38x16 clips activity strip to 1 row; 9x12 does not crash or corrupt."""
    s = ctx.new_session("t2e404")
    s.start(size="38x16", yolo=True, scenario=SCENARIO_PATH)
    s.submit("[SC:todo_hold g_narrow:Narrow todo task]", settle=False)
    s.wait_for(r"[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]\s+Narrow todo task")
    s.wait_for(r"esc to interrupt")
    f38 = s.grab_fast()
    plain38 = f38.plain_rows()
    for i, ln in enumerate(plain38):
        if display_width(ln) > 38:
            raise TestFailure(f"Row {i} exceeded 38 cols: {ln!r}")
    r_box, _ = f38.find_row(r"^\s*╭")
    act_rows = [
        (i, ln)
        for i, ln in enumerate(plain38)
        if any(ch in BRAILLE_SPINNER for ch in ln)
        and re.search(r"esc to interrupt|working|streaming|running|thinking|\d+\.\ds", ln, re.I)
        and "Narrow todo task" not in ln
    ]
    if len(act_rows) != 1 or act_rows[0][0] != r_box - 1 or first_nonspace_col(act_rows[0][1]) != 1:
        raise TestFailure(
            f"Expected activity strip to occupy exactly 1 row immediately above composer (row {r_box - 1}, col 1), "
            f"got {act_rows!r}.\n{f38.dump()}"
        )
    s.resize("9x12", settle=False)
    time.sleep(0.2)
    info = s.pane_info()
    if info["dead"]:
        raise TestFailure(f"Plasma exited/crashed at 9x12: {info}")
    s.provider("release", "g_narrow")
    s.resize("80x24", settle=False)
    s.wait_for("todo-done")


def _t2_e4_05(ctx: TestContext) -> None:
    """Slow-streaming partial tool arguments animate braille spinner (never static '›')."""
    s = ctx.new_session("t2e405")
    s.start(size="100x30", yolo=True, scenario=SCENARIO_PATH)
    s.submit("[SC:slow_stream_args]", settle=False)
    s.wait_for(r"[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]\s+shell")
    frames = s.sample_frames(count=5, interval_s=0.09, ansi=False)
    s.provider("release", "stream_arg")
    s.wait_for("stream-arg-done")

    glyphs = []
    for f in frames:
        for ln in f.plain_rows():
            if "shell" in ln and "SC:slow_stream_args" not in ln:
                g = next((c for c in ln if c in BRAILLE_SPINNER), None)
                if g:
                    glyphs.append(g)
                elif "›" in ln:
                    raise TestFailure(f"Streaming tool row showed static '›': {ln!r}")
    if len(set(glyphs)) < 2:
        raise TestFailure(f"Expected braille spinner animation while tool arguments stream, got {glyphs!r}")


def _t2_e5_01(ctx: TestContext) -> None:
    """Orb width breakpoints (MARGIN=1, inner=w-2): 52 (14x7) -> 51/34 (8x4) -> 33/10 (1-line) -> 9 (hidden) -> 80 (14x7)."""
    s = ctx.new_session("t2e501")
    s.start(size="52x24", env={"COLORTERM": "truecolor"})
    time.sleep(0.2)
    f52 = s.grab_fast()
    r52 = [ln for ln in f52.plain_rows() if any(c in ORB_BLOCKS for c in ln)]
    _, w52 = f52.find_row("plasma")
    if not (4 <= len(r52) <= 7) or (substring_col(w52, "plasma") or 0) < 16:
        raise TestFailure(f"Expected 14x7 orb at 52x24 (wordmark col>=16), got {len(r52)} rows.\n{f52.dump()}")

    for sz in ("51x24", "34x24"):
        s.resize(sz, settle=False)
        time.sleep(0.2)
        f = s.grab_fast()
        rows = [ln for ln in f.plain_rows() if any(c in ORB_BLOCKS for c in ln)]
        _, wf = f.find_row("plasma")
        wcol = substring_col(wf, "plasma") or 0
        if not (2 <= len(rows) <= 4) or not (9 <= wcol <= 15):
            raise TestFailure(f"Expected 8x4 mini orb at {sz} (wordmark col 9..15), got {len(rows)} rows, wcol={wcol}.\n{f.dump()}")

    for sz in ("33x24", "10x20"):
        s.resize(sz, settle=False)
        time.sleep(0.2)
        f = s.grab_fast()
        if any(c in ORB_BLOCKS for c in f.plain_text()):
            raise TestFailure(f"Expected 1-line mark (no half-block orb) at {sz}.\n{f.dump()}")
        if not any(m in f.plain_text() for m in ("◈", "◉", "◎")):
            raise TestFailure(f"Expected 1-line welcome mark glyph at {sz}.\n{f.dump()}")
        if sz == "33x24" and "plasma" not in f.plain_text():
            raise TestFailure(f"Expected 'plasma' in 1-line welcome mark at {sz}.\n{f.dump()}")

    s.resize("9x20", settle=False)
    time.sleep(0.2)
    f9 = s.grab_fast()
    if s.pane_info()["dead"]:
        raise TestFailure("Plasma crashed at 9x20")
    if any(m in f9.plain_text() for m in ("◈", "◉", "◎")) or any(c in ORB_BLOCKS for c in f9.plain_text()) or "plasma" in f9.plain_text():
        raise TestFailure(f"Expected welcome hidden at 9x20.\n{f9.dump()}")

    s.resize("80x24", settle=False)
    time.sleep(0.2)
    f80 = s.grab_fast()
    r80 = [ln for ln in f80.plain_rows() if any(c in ORB_BLOCKS for c in ln)]
    _, w80 = f80.find_row("plasma")
    if not (4 <= len(r80) <= 7) or (substring_col(w80, "plasma") or 0) < 16:
        raise TestFailure(f"Expected 14x7 orb restored at 80x24, got {len(r80)} rows.\n{f80.dump()}")


def _t2_e5_02(ctx: TestContext) -> None:
    """Short 80x12 empty session keeps top of 14x7 orb and 'plasma' visible (not sliced at row 0)."""
    s = ctx.new_session("t2e502")
    s.start(size="80x12", env={"COLORTERM": "truecolor"})
    time.sleep(0.25)
    snap = s.screen(full=True)
    rows = snap.plain_rows()
    orb_rows = [i for i, ln in enumerate(rows) if any(c in ORB_BLOCKS for c in ln)]
    r_word, w_line = snap.find_row("plasma")
    if len(orb_rows) < 5 or orb_rows[0] > 1 or r_word > 2 or (substring_col(w_line, "plasma") or 0) < 16:
        raise TestFailure(
            f"Expected unclipped full 14x7 orb near top (>=5 half-block rows, start<=1, wordmark<=2) at 80x12, "
            f"got orb_rows={orb_rows}, r_word={r_word}.\n{snap.dump()}"
        )
    txt = snap.plain_text()
    for expected in ("plasma", "/ commands", "ctrl+s"):
        if expected not in txt:
            raise TestFailure(f"Expected {expected!r} visible without clipping at 80x12.\n{snap.dump()}")


def _t2_e5_03(ctx: TestContext) -> None:
    """--first-run (no model/provider) shows 'no model' and still animates orb."""
    s = ctx.new_session("t2e503")
    s.start(size="100x30", first_run=True, env={"COLORTERM": "truecolor"})
    frames = s.sample_frames(count=3, interval_s=0.20, ansi=True)
    if "no model" not in frames[0].plain_text():
        raise TestFailure(f"Expected 'no model' warning on --first-run.\n{frames[0].dump()}")
    if len({welcome_orb_region(f) for f in frames}) < 2:
        raise TestFailure("Expected orb to animate even in disconnected --first-run state")


def _t2_e5_04(ctx: TestContext) -> None:
    """Focus-out (CSI O) pauses orb ticks; focus-in (CSI I) resumes orb animation."""
    s = ctx.new_session("t2e504")
    s.start(size="100x30", env={"COLORTERM": "truecolor"})
    pre = s.sample_frames(count=2, interval_s=0.20, ansi=True)
    if welcome_orb_region(pre[0]) == welcome_orb_region(pre[1]):
        raise TestFailure("Orb not animating initially")

    s.keys("hex:1b5b4f", settle=False)  # FocusLost
    time.sleep(0.25)
    u1 = s.grab_fast(ansi=True)
    time.sleep(0.40)
    u2 = s.grab_fast(ansi=True)
    if normalize_caret(u1.raw) != normalize_caret(u2.raw):
        raise TestFailure("Orb continued animating after FocusLost (CSI O)")

    s.keys("hex:1b5b49", settle=False)  # FocusGained
    resumed = s.sample_frames(count=4, interval_s=0.20, ansi=True)
    if len({welcome_orb_region(f) for f in resumed}) < 2:
        raise TestFailure("Orb did not resume animating after FocusGained (CSI I)")


def _t2_e5_05(ctx: TestContext) -> None:
    """Inline welcome paint_top animates with history_size==0 and erases all top orb rows on submit."""
    s = ctx.new_session("t2e505")
    s.start(size="100x30", inline=True, env={"COLORTERM": "truecolor"})
    f1 = s.grab_fast(ansi=True)
    time.sleep(0.20)
    f2 = s.grab_fast(ansi=True)
    info = s.pane_info()
    if info["hist"] != 0:
        raise TestFailure(f"Inline welcome orb polluted scrollback (history_size={info['hist']})")
    if welcome_orb_region(f1) == welcome_orb_region(f2):
        raise TestFailure("Inline welcome orb did not animate")

    s.submit("::say clear-top-orb", settle=False)
    s.wait_for(r"^\s+clear-top-orb\s*$", history=True)
    time.sleep(0.15)
    after = s.screen(scrollback=True, full=True)
    for idx, ln in enumerate(after.plain_rows()[:8]):
        if any(c in HALF_BLOCKS or c == "∘" for c in ln) or "plasma" in ln:
            raise TestFailure(f"Stale orb/wordmark fragment remained on row {idx}: {ln!r}.\n{after.dump()}")
    s.stop()

    # Wide CJK branch name in --inline paint_top must render intact without inserted spaces.
    s2 = ctx.new_session("t2e505cjk")
    s2.start(
        size="110x30",
        inline=True,
        git=True,
        git_branch="feat/日本語ブランチ",
        env={"COLORTERM": "truecolor"},
    )
    time.sleep(0.25)
    cjk_snap = s2.grab_fast()
    cjk_top = "\n".join(cjk_snap.plain_rows()[:8])
    if "feat/日本語ブランチ" not in cjk_top:
        raise TestFailure(f"Expected intact CJK branch 'feat/日本語ブランチ' in inline paint_top.\n{cjk_snap.dump()}")
    if "feat/日 本 語" in cjk_top:
        raise TestFailure(f"Wide CJK branch had spaces injected by paint_top.\n{cjk_snap.dump()}")
    s2.stop()


def _t2_e6_01(ctx: TestContext) -> None:
    """TERM=dumb in real PTY refuses interactive launch cleanly with zero ESC bytes."""
    rc, raw = run_pty_dumb(ctx.bin_dir, ctx.drive_dir)
    if rc == 0:
        raise TestFailure(f"Expected non-zero exit code on TERM=dumb, got {rc}. Output: {raw!r}")
    if b"\x1b" in raw:
        raise TestFailure(f"Expected zero ESC (0x1b) bytes on TERM=dumb refusal, got: {raw!r}")
    txt = raw.decode("utf-8", errors="replace")
    if "TERM=dumb" not in txt or "xterm-256color" not in txt:
        raise TestFailure(f"Expected TERM=dumb and xterm-256color guidance, got: {txt!r}")


def _t2_e6_02(ctx: TestContext) -> None:
    """NO_COLOR=1 overrides COLORTERM=truecolor while keeping bold attributes."""
    s = ctx.new_session("t2e602")
    s.start(
        size="100x30",
        yolo=True,
        scenario=SCENARIO_PATH,
        env={"COLORTERM": "truecolor", "NO_COLOR": "1"},
    )
    time.sleep(0.25)
    w = s.grab_fast(ansi=True)
    assert_no_color(w.raw, "T2-E6-02 welcome")
    if any(c in ORB_BLOCKS for c in w.plain_text()):
        raise TestFailure(f"Expected no half-block orb chars in NO_COLOR welcome.\n{w.dump()}")
    if not any(c in "░▒▓" for c in strip_ansi(welcome_orb_region(w))):
        raise TestFailure(f"Expected mono shaded orb blocks (░▒▓) in welcome orb region.\n{w.dump()}")
    w_bold = "".join(sp.text for sp in inspect_sgr(w.raw).spans if sp.bold)
    if "plasma" not in w_bold:
        raise TestFailure(f"Expected bold 'plasma' wordmark in NO_COLOR, bold text={w_bold!r}")

    s.submit("[SC:bold_prose]", settle=False)
    s.wait_for("Bold")
    s.submit("::hold g_nc", settle=False)
    s.wait_for("holding partial answer")
    live = s.grab_fast(ansi=True)
    s.provider("release", "g_nc", sticky=True)
    s.wait_for("released tail")
    rep = assert_no_color(live.raw, "T2-E6-02 live")
    if not any("Bold" in t for t in rep.bold_texts()):
        raise TestFailure("Expected bold emphasis on **Bold** prose in NO_COLOR=1")


def _t2_e6_03(ctx: TestContext) -> None:
    """PLASMA_COLOR=256 beats NO_COLOR=1 and COLORTERM=truecolor."""
    s = ctx.new_session("t2e603")
    s.start(
        size="100x30",
        env={"PLASMA_COLOR": "256", "NO_COLOR": "1", "COLORTERM": "truecolor"},
    )
    time.sleep(0.25)
    w = s.grab_fast(ansi=True)
    rep = inspect_sgr(w.raw)
    if rep.has_truecolor() or not rep.has_256() or len(set(rep.c256_fgs)) < 3:
        raise TestFailure(
            f"Expected PLASMA_COLOR=256 (>=3 distinct 256 fg colors) to win over NO_COLOR & truecolor: "
            f"256={len(set(rep.c256_fgs))}, rgb={len(rep.rgb_fgs)}"
        )
    if not any(c in ORB_BLOCKS for c in w.plain_text()):
        raise TestFailure(f"Expected half-block orb chars in 256-color welcome.\n{w.dump()}")


def _t2_e6_04(ctx: TestContext) -> None:
    """PLASMA_COLOR=16 + PLASMA_BACKGROUND=light uses normal 16-color SGR (not 90..97 on accents)."""
    s = ctx.new_session("t2e604")
    s.start(
        size="100x30",
        scenario=SCENARIO_PATH,
        env={"PLASMA_COLOR": "16", "PLASMA_BACKGROUND": "light"},
    )
    time.sleep(0.25)
    w = s.grab_fast(ansi=True)
    s.submit("[SC:bold_prose]", settle=False)
    s.wait_for("Bold")
    snap = s.screen(ansi=True, full=True)
    for label, text in (("welcome", w.raw), ("prose", snap.raw)):
        rep = inspect_sgr(text)
        if rep.has_truecolor() or rep.has_256():
            raise TestFailure(f"Unexpected RGB/256 codes in 16-color {label}")
        if not any(30 <= c <= 37 for c in rep.c16_fgs):
            raise TestFailure(f"Expected normal-intensity 30..37 SGR codes in light 16-color {label}, got {rep.c16_fgs}")
        bright = [c for c in rep.c16_fgs if 91 <= c <= 97]
        if bright:
            raise TestFailure(f"Unexpected bright-on-light 16-color accent {bright} in {label}")


def _t2_e6_05(ctx: TestContext) -> None:
    """LC_ALL=C triggers ASCII glyphs; PLASMA_GLYPHS=blocks overrides LC_ALL=C."""
    s1 = ctx.new_session("t2e605a")
    s1.start(size="100x30", env={"LC_ALL": "C"})
    time.sleep(0.25)
    fa = s1.grab_fast()
    txt_a = fa.plain_text()
    orb_rows_a = [strip_ansi(ln) for ln in welcome_orb_region(fa).splitlines()]
    orb_hits_a = [ln for ln in orb_rows_a if any(c in "*#@" for c in ln[1:15])]
    if any(ord(c) > 127 for c in txt_a) or len(orb_hits_a) < 2:
        raise TestFailure(f"Expected ASCII orb and glyphs under LC_ALL=C.\n{fa.dump()}")
    s1.stop()

    s2 = ctx.new_session("t2e605b")
    s2.start(size="100x30", env={"LC_ALL": "C", "PLASMA_GLYPHS": "blocks"})
    time.sleep(0.25)
    fb = s2.grab_fast()
    txt_b = fb.plain_text()
    if "╭" not in txt_b or not any(c in ORB_BLOCKS for c in txt_b):
        raise TestFailure(f"Expected Unicode block glyphs when PLASMA_GLYPHS=blocks overrides LC_ALL=C.\n{fb.dump()}")
    s2.stop()


TESTS: list[TestCase] = [
    TestCase("T2-E1-01", 2, "E1", "Empty code fences (unlabeled 3 rows, labeled 4 rows)", _t2_e1_01),
    TestCase("T2-E1-02", 2, "E1", "Long code line clips at right border with →", _t2_e1_02),
    TestCase("T2-E1-03", 2, "E1", "Narrow 40x16 table renders cleanly without mid dividers", _t2_e1_03),
    TestCase("T2-E1-04", 2, "E1", "Short 80x12 terminal keeps transcript and composer intact", _t2_e1_04),
    TestCase("T2-E1-05", 2, "E1", "Mixed ToolRun stacks reads tightly and separates edit", _t2_e1_05),
    TestCase("T2-E2-01", 2, "E2", "Narrow 40x16 user prompt & headings align on left rail", _t2_e2_01),
    TestCase("T2-E2-02", 2, "E2", "Wide 160x48 headings left-align on prose rail", _t2_e2_02),
    TestCase("T2-E2-03", 2, "E2", "40x20 overlong heading wraps left-aligned with rule below", _t2_e2_03),
    TestCase("T2-E2-04", 2, "E2", "40x20 CJK + emoji wrapped prompt hanging indent", _t2_e2_04),
    TestCase("T2-E2-05", 2, "E2", "Unified rails across errors/tools/prose at 40x24 & 160x48", _t2_e2_05),
    TestCase("T2-E3-01", 2, "E3", "User '!' shell command keeps output visible in compact mode", _t2_e3_01),
    TestCase("T2-E3-02", 2, "E3", "File edit diffs remain visible in default compact mode", _t2_e3_02),
    TestCase("T2-E3-03", 2, "E3", "Non-zero exit and stderr diagnostics remain visible", _t2_e3_03),
    TestCase("T2-E3-04", 2, "E3", "Narrow 52x24 clipped header preserves 'no matches' tag", _t2_e3_04),
    TestCase("T2-E3-05", 2, "E3", "Inline Ctrl+O scope: committed stays folded, new expands", _t2_e3_05),
    TestCase("T2-E4-01", 2, "E4", "Concurrent shell calls + todo + strip animate together", _t2_e4_01),
    TestCase("T2-E4-02", 2, "E4", "Settled session removes strip and produces 0 redraw ticks", _t2_e4_02),
    TestCase("T2-E4-03", 2, "E4", "Permission wait indicator in TrueColor and NO_COLOR", _t2_e4_03),
    TestCase("T2-E4-04", 2, "E4", "Narrow 38x16 and tiny 9x12 live activity stability", _t2_e4_04),
    TestCase("T2-E4-05", 2, "E4", "Slow-streaming partial tool args animate braille spinner", _t2_e4_05),
    TestCase("T2-E5-01", 2, "E5", "Orb width breakpoints 52->51->34->33->10->9->80", _t2_e5_01),
    TestCase("T2-E5-02", 2, "E5", "Short 80x12 empty session keeps orb top unclipped", _t2_e5_02),
    TestCase("T2-E5-03", 2, "E5", "--first-run disconnected orb shows warning and animates", _t2_e5_03),
    TestCase("T2-E5-04", 2, "E5", "FocusLost (CSI O) pauses orb ticks; FocusGained resumes", _t2_e5_04),
    TestCase("T2-E5-05", 2, "E5", "Inline paint_top animates (hist=0) and erases on submit", _t2_e5_05),
    TestCase("T2-E6-01", 2, "E6", "TERM=dumb PTY refusal: non-zero exit, zero ESC bytes", _t2_e6_01),
    TestCase("T2-E6-02", 2, "E6", "NO_COLOR=1 overrides COLORTERM=truecolor with bold kept", _t2_e6_02),
    TestCase("T2-E6-03", 2, "E6", "PLASMA_COLOR=256 overrides NO_COLOR=1 and COLORTERM", _t2_e6_03),
    TestCase("T2-E6-04", 2, "E6", "PLASMA_COLOR=16 + light background uses normal 16-color", _t2_e6_04),
    TestCase("T2-E6-05", 2, "E6", "LC_ALL=C ASCII detection & PLASMA_GLYPHS=blocks override", _t2_e6_05),
]
