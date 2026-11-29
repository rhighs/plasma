"""Tier 1 Feature Coverage tests (30 cases: T1-E1-01 .. T1-E6-05)."""

from __future__ import annotations

import re
import time
from pathlib import Path

from .harness import (
    ASCII_ORB_CHARS,
    ASCII_SPINNER,
    BRAILLE_SPINNER,
    HALF_BLOCKS,
    MONO_ORB_BLOCKS,
    ORB_BLOCKS,
    TestCase,
    TestContext,
    TestFailure,
    assert_no_color,
    classify_plasma_hue,
    contrast_ratio,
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


def _t1_e1_01(ctx: TestContext) -> None:
    """Tight ToolRun single-line stacking: 4 consecutive read calls stack with 0 blank rows."""
    s = ctx.new_session("t1e101")
    s.start(
        size="100x32",
        yolo=True,
        files={f"f{i}.txt": f"file {i}\n" for i in range(4)},
    )
    s.submit("::reads 4", settle=False)
    s.wait_for("4 reads done")
    # Click grouped summary chevron '▸' (without Ctrl+O) so calls remain single-line collapsed
    pre = s.screen(full=True)
    r_sum, sum_line = pre.find_row(r"▸")
    s.mouse("click", max(2, substring_col(sum_line, "✓") or 3), r_sum)
    snap = s.screen(full=True)
    rows = snap.plain_rows()
    read_rows = [i for i, ln in enumerate(rows) if re.search(r"read\b.*f[0-3]\.txt", ln)]
    if len(read_rows) < 4:
        raise TestFailure(f"Expected 4 read call rows after expanding group, got {read_rows}.\n{snap.dump()}")
    for a, b in zip(read_rows, read_rows[1:]):
        if b - a != 1:
            raise TestFailure(
                f"Expected consecutive single-line reads to stack with 0 blank rows, "
                f"got rows {read_rows}.\n{snap.dump()}"
            )


def _t1_e1_02(ctx: TestContext) -> None:
    """Single-line read + multi-line edit diff + single-line read have blank row around edit."""
    s = ctx.new_session("t1e102")
    s.start(
        size="100x36",
        yolo=True,
        scenario=SCENARIO_PATH,
        files={"a.txt": "old\n", "b.txt": "ok\n"},
    )
    s.submit('::tool read {"path":"a.txt"}', settle=False)
    s.wait_for("read finished")
    s.submit("[SC:read_edit_read]", settle=False)
    s.wait_for("edited")
    snap = s.screen(full=True)
    rows = snap.plain_rows()
    read_rows = [i for i, ln in enumerate(rows) if re.search(r"read\b.*b\.txt", ln)]
    edit_rows = [i for i, ln in enumerate(rows) if re.search(r"edit\b.*a\.txt", ln)]
    if len(read_rows) < 2 or not edit_rows:
        raise TestFailure(f"Missing read/edit rows: reads={read_rows}, edit={edit_rows}.\n{snap.dump()}")
    first_read, second_read = read_rows[0], read_rows[-1]
    edit_hdr = edit_rows[0]
    if not (first_read < edit_hdr < second_read):
        raise TestFailure(f"Unexpected ordering reads={read_rows}, edit={edit_hdr}.\n{snap.dump()}")
    if "✓" not in rows[edit_hdr] or "✗" in "\n".join(rows[first_read : second_read + 2]):
        raise TestFailure(f"Expected succeeded edit diff in read_edit_read.\n{snap.dump()}")
    # Both read calls remain single-line collapsed while multi-line edit diff gets blank padding around it
    if rows[first_read + 1].strip() != "" or rows[edit_hdr - 1].strip() != "" or edit_hdr - first_read != 2:
        raise TestFailure(
            f"Expected single-line first read + blank row before edit (first={first_read}, edit={edit_hdr}).\n{snap.dump()}"
        )
    if rows[second_read - 1].strip() != "" or second_read - edit_hdr < 4:
        raise TestFailure(
            f"Expected multi-line edit + blank row before second read (edit={edit_hdr}, second={second_read}).\n{snap.dump()}"
        )
    if rows[second_read + 1].strip() != "" or "⎿" in "\n".join(rows[first_read : second_read + 2]):
        raise TestFailure(
            f"Expected second read to stay single-line collapsed without '⎿' body.\n{snap.dump()}"
        )


def _t1_e1_03(ctx: TestContext) -> None:
    """TAIL_GAP = 1: exactly 1 blank row between transcript tail and composer top border."""
    s = ctx.new_session("t1e103")
    s.start(size="100x30")
    s.submit("::long 18", settle=False)
    s.wait_for("END-OF-LONG 18")
    s.submit("::say tail-gap-check", settle=False)
    s.wait_for(r"^\s*tail-gap-check\s*$")
    snap = s.screen(full=True)
    r_ans, _ = snap.find_row(r"^\s*tail-gap-check\s*$")
    rows = snap.plain_rows()
    composer_tops = [i for i, ln in enumerate(rows) if i > r_ans and "╭" in ln]
    if not composer_tops:
        raise TestFailure(f"Composer top border '╭' not found below answer.\n{snap.dump()}")
    r_box = composer_tops[0]
    if r_box - r_ans != 2:
        raise TestFailure(
            f"Expected TAIL_GAP=1 (r_box - r_ans == 2), got r_ans={r_ans}, r_box={r_box}.\n{snap.dump()}"
        )


def _t1_e1_04(ctx: TestContext) -> None:
    """Code fence panels omit empty top/bottom padding; header row only when language exists."""
    s = ctx.new_session("t1e104")
    s.start(size="100x30", scenario=SCENARIO_PATH, env={"COLORTERM": "truecolor"})
    s.submit("[SC:fence_rust]", settle=False)
    s.wait_for(r"fn main\(\)")
    s.submit("[SC:fence_plain]", settle=False)
    s.wait_for("plain_line")
    snap = s.screen(ansi=True, full=True)
    rows = snap.plain_rows()
    ansi_lines = parse_ansi_lines(snap.raw)[1:]  # skip header line

    def row_has_bg(idx: int) -> bool:
        return idx < len(ansi_lines) and any(sp.bg is not None for sp in ansi_lines[idx])

    # Check rust fence: header row immediately above fn main(), zero empty panel-bg padding rows
    r_fn, _ = snap.find_row(r"fn main\(\)")
    if "rust" not in rows[r_fn - 1]:
        raise TestFailure(f"Expected 'rust' header immediately above fn main(), got {rows[r_fn - 1]!r}.\n{snap.dump()}")
    if row_has_bg(r_fn + 1) or rows[r_fn + 1].strip() != "":
        raise TestFailure(f"Expected no bottom padding row inside rust fence, got {rows[r_fn + 1]!r}.\n{snap.dump()}")

    # Check unlabeled fence: no header row, no top/bottom padding rows
    r_plain, _ = snap.find_row(r"plain_line")
    if row_has_bg(r_plain - 1) or rows[r_plain - 1].strip() != "":
        raise TestFailure(f"Expected no header/padding above unlabeled fence, got {rows[r_plain - 1]!r}.\n{snap.dump()}")
    if row_has_bg(r_plain + 1) or rows[r_plain + 1].strip() != "":
        raise TestFailure(f"Expected no padding below unlabeled fence, got {rows[r_plain + 1]!r}.\n{snap.dump()}")


def _t1_e1_05(ctx: TestContext) -> None:
    """Wrapped markdown table keeps header divider without mid-body row dividers."""
    s = ctx.new_session("t1e105")
    s.start(size="70x30", scenario=SCENARIO_PATH)
    s.submit("[SC:table_wrapped]", settle=False)
    s.wait_for("gamma")
    snap = s.screen(full=True)
    rows = snap.plain_rows()
    r_hdr, _ = snap.find_row(r"Name.*Notes")
    r_gamma, _ = snap.find_row(r"gamma")
    if r_gamma - r_hdr < 5:
        raise TestFailure(
            f"Expected wrapped table rows between header ({r_hdr}) and gamma ({r_gamma}).\n{snap.dump()}"
        )
    table_slice = rows[r_hdr : r_gamma + 2]
    dividers = [ln for ln in table_slice if "├─" in ln or "├" in ln]
    if len(dividers) != 1:
        raise TestFailure(
            f"Expected exactly 1 header divider in wrapped table, found {len(dividers)}: {dividers!r}.\n{snap.dump()}"
        )
    if not any("└" in ln or "╰" in ln for ln in rows[r_gamma : r_gamma + 3]):
        raise TestFailure(f"Expected closing bottom border after gamma.\n{snap.dump()}")


def _t1_e2_01(ctx: TestContext) -> None:
    """Wrapped user prompt keeps hanging indent matching '✦ ' mark."""
    s = ctx.new_session("t1e201")
    s.start(size="60x28")
    prompt = (
        "This is a very long user prompt designed to wrap cleanly "
        "across three or more visual lines inside a sixty column terminal window"
    )
    s.submit(prompt, settle=False)
    s.wait_for(r"ok#\d+")
    snap = s.screen(full=True)
    r0, line0 = snap.find_row(r"✦\s+This is a very long")
    text_col = substring_col(line0, "This")
    if text_col is None or text_col == 0:
        raise TestFailure(f"Could not find 'This' after '✦ ': {line0!r}")
    rows = snap.plain_rows()
    # Find continuation lines until blank line or ok#1
    cont = []
    for ln in rows[r0 + 1 :]:
        if not ln.strip() or "ok#1" in ln:
            break
        cont.append(ln)
    if len(cont) < 2:
        raise TestFailure(f"Expected >= 2 wrapped continuation lines at 60 cols, got {cont!r}.\n{snap.dump()}")
    for ln in cont:
        col = first_nonspace_col(ln)
        if col != text_col:
            raise TestFailure(
                f"Wrapped user prompt line misaligned: expected col {text_col}, got {col} in {ln!r}.\n{snap.dump()}"
            )


def _t1_e2_02(ctx: TestContext) -> None:
    """H1/H2 headings left-align on prose rail with trailing rule (never centered)."""
    s = ctx.new_session("t1e202")
    s.start(size="120x32", scenario=SCENARIO_PATH)
    s.submit("[SC:headings_left]", settle=False)
    s.wait_for("Body two")
    snap = s.screen(full=True)
    _, h1_line = snap.find_row("Heading One")
    _, b1_line = snap.find_row("Body one")
    _, h2_line = snap.find_row("Heading Two")
    _, b2_line = snap.find_row("Body two")

    c_h1 = substring_col(h1_line, "Heading One")
    c_b1 = substring_col(b1_line, "Body one")
    c_h2 = substring_col(h2_line, "Heading Two")
    c_b2 = substring_col(b2_line, "Body two")
    if not (c_h1 == c_b1 == c_h2 == c_b2):
        raise TestFailure(
            f"Headings not left-aligned with prose rail: h1={c_h1}, b1={c_b1}, h2={c_h2}, b2={c_b2}.\n{snap.dump()}"
        )
    # Trailing rule only to the right of heading text
    h1_prefix = h1_line[: h1_line.index("Heading One")]
    h1_suffix = h1_line[h1_line.index("Heading One") + len("Heading One") :]
    if "━" in h1_prefix or "─" in h1_prefix or "━" not in h1_suffix:
        raise TestFailure(f"H1 rule must be trailing only: {h1_line!r}")
    h2_prefix = h2_line[: h2_line.index("Heading Two")]
    h2_suffix = h2_line[h2_line.index("Heading Two") + len("Heading Two") :]
    if "━" in h2_prefix or "─" in h2_prefix or "─" not in h2_suffix:
        raise TestFailure(f"H2 rule must be trailing only: {h2_line!r}")


def _t1_e2_03(ctx: TestContext) -> None:
    """Unified left visual rail across user prompt, reasoning, assistant prose, and system notice."""
    s = ctx.new_session("t1e203")
    s.start(size="100x36", model="replay/reasoner")
    s.submit("::reason deliberating step", settle=False)
    s.wait_for("reasoned answer")
    s.submit("/compact", settle=False)
    compact_rx = r"nothing to compact|compacting the session|compaction (?:running|done|failed)|summar"
    s.wait_for(compact_rx, ignore_case=True)
    snap = s.screen(full=True)
    _, u_line = snap.find_row(r"✦\s+::reason")
    _, r_line = snap.find_row(r"^\s+deliberating step")
    _, p_line = snap.find_row(r"^\s+reasoned answer")
    _, n_line = snap.find_row(re.compile(compact_rx, re.I))

    c_u = substring_col(u_line, "::reason")
    c_r = substring_col(r_line, "deliberating")
    c_p = substring_col(p_line, "reasoned")
    if not (c_u == c_r == c_p == 3):
        raise TestFailure(
            f"Left rail mismatch across user/reasoning/prose: user={c_u}, reason={c_r}, prose={c_p}.\n{snap.dump()}"
        )
    # /compact notice either renders in the composer bottom border (╰... notice ╯) or as a transcript block on the unified rail
    if "╰" in n_line or "+-" in n_line:
        if first_nonspace_col(n_line) != 0 or display_width(n_line) != 100 or not n_line.rstrip().endswith(("╯", "+")):
            raise TestFailure(f"/compact composer border notice misaligned: {n_line!r}.\n{snap.dump()}")
    else:
        nc = first_nonspace_col(n_line)
        if nc not in (1, c_u):
            raise TestFailure(f"/compact transcript notice misaligned (col={nc}, expected 1 or {c_u}): {n_line!r}.\n{snap.dump()}")


def _t1_e2_04(ctx: TestContext) -> None:
    """Tool calls and edit diff align on unified transcript rail with prose."""
    s = ctx.new_session("t1e204")
    s.start(size="100x36", yolo=True, scenario=SCENARIO_PATH, files={"app.rs": "fn f() { old }\n"})
    s.submit('::tool read {"path":"app.rs"}', settle=False)
    s.wait_for("read finished")
    s.submit("[SC:single_edit]", settle=False)
    s.wait_for("edit finished")
    s.keys("ctrl+o")
    snap = s.screen(full=True)
    _, u_line = snap.find_row(r"✦\s+\[SC:single_edit\]")
    _, t_line = snap.find_row(r"[✓✗]\s+edit\b.*app\.rs")
    _, p_line = snap.find_row("edit finished")
    c_u = substring_col(u_line, "[SC:single_edit]")
    c_p = substring_col(p_line, "edit finished")
    c_t_glyph = first_nonspace_col(t_line)
    c_t_edit = substring_col(t_line, "edit")
    if not (c_u == c_p == c_t_edit == 3) or c_t_glyph != 1:
        raise TestFailure(
            f"Tool/prompt rail mismatch: user={c_u}, prose={c_p}, glyph={c_t_glyph}, edit={c_t_edit}.\n{snap.dump()}"
        )
    # Diff lines (never matching user prompt '✦') must align on unified diff rail (col 3 for -/+, col 5 for code)
    diff_rows = [(i, ln) for i, ln in snap.find_rows(r"^\s*[+-]\s+fn f") if "✦" not in ln]
    if len(diff_rows) < 2:
        raise TestFailure(f"Expected >= 2 diff lines ('-' and '+'), got {diff_rows}.\n{snap.dump()}")
    for _, dln in diff_rows:
        dc = first_nonspace_col(dln)
        code_col = substring_col(dln, "fn f")
        if dc != c_u or code_col != c_u + 2:
            raise TestFailure(
                f"Diff line rail misaligned (expected sign@{c_u}, code@{c_u + 2}; got sign@{dc}, code@{code_col}): {dln!r}.\n{snap.dump()}"
            )


def _t1_e2_05(ctx: TestContext) -> None:
    """Welcome intro, todo panel rail, and live activity strip align on unified left rail."""
    s = ctx.new_session("t1e205")
    s.start(size="100x36", yolo=True, scenario=SCENARIO_PATH)
    time.sleep(0.2)
    welcome = s.grab_fast()
    orb_cols = [
        first_nonspace_col(ln)
        for ln in welcome.plain_rows()
        if any(c in ORB_BLOCKS for c in ln) and first_nonspace_col(ln) is not None
    ]
    _, w_line = welcome.find_row("plasma")
    w_word_col = substring_col(w_line, "plasma")

    s.submit("[SC:todo_hold g1:Audit rails]", settle=False)
    s.wait_for(r"^\s*[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏○]\s+Audit rails")
    live = s.grab_fast()
    _, todo_hdr = live.find_row(r"^\s*Tasks\b")
    _, todo_item = live.find_row(r"^\s+[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏○]\s+Audit rails")
    act_rows = [
        (i, ln)
        for i, ln in enumerate(live.plain_rows())
        if any(ch in BRAILLE_SPINNER for ch in ln)
        and re.search(r"esc to interrupt|working|streaming|running|thinking", ln, re.I)
        and "Audit rails" not in ln
    ]
    if len(act_rows) != 1:
        raise TestFailure(f"Expected exactly 1 live activity strip row, found {act_rows!r}.\n{live.dump()}")
    act_col = first_nonspace_col(act_rows[0][1])
    todo_hdr_col = first_nonspace_col(todo_hdr)
    todo_col = first_nonspace_col(todo_item)
    s.provider("release", "g1")
    s.wait_for("todo-done")

    if not orb_cols or min(orb_cols) < 1 or min(orb_cols) > 5 or w_word_col != 18:
        raise TestFailure(
            f"Welcome intro left rail misaligned: orb_cols={orb_cols}, wordmark_col={w_word_col}.\n{welcome.dump()}"
        )
    if todo_hdr_col != 1 or todo_col != 3:
        raise TestFailure(
            f"Todo panel misaligned (expected hdr@1, item@3): hdr={todo_hdr_col}, item={todo_col}.\n{live.dump()}"
        )
    if act_col != 1:
        raise TestFailure(f"Activity strip misaligned (expected GUTTER=1, got {act_col}): {act_rows[0][1]!r}.\n{live.dump()}")


def _t1_e3_01(ctx: TestContext) -> None:
    """Default compact mode collapses model shell call and hides stdout."""
    s = ctx.new_session("t1e301")
    s.start(size="120x36", yolo=True, scenario=SCENARIO_PATH)
    s.submit("[SC:shell_clean LINE_OUT]", settle=False)
    s.wait_for("shell-clean-done")
    snap = s.screen(full=True)
    txt = snap.plain_text()
    if "✓" not in txt:
        raise TestFailure(f"Expected collapsed '✓' tool row.\n{snap.dump()}")
    for hidden in ("LINE_OUT_1", "LINE_OUT_2"):
        if hidden in txt:
            raise TestFailure(f"Expected {hidden!r} to be collapsed/hidden in compact mode.\n{snap.dump()}")


def _t1_e3_02(ctx: TestContext) -> None:
    """Settled non-diff model calls (grep, glob, read, web_fetch, mcp__mock__*) collapse cleanly."""
    with LocalHttpServer() as http:
        s = ctx.new_session("t1e302")
        mcp_script = write_mock_mcp_server(s.drive_dir / "mock_mcp.py")
        cfg = "\n[web]\nallow_private = true\n" + mcp_config_toml(mcp_script, "mock")
        s.start(
            size="120x36",
            yolo=True,
            scenario=SCENARIO_PATH,
            config=cfg,
            files={"alpha.rs": "fn alpha_secret() {\n    println!(\"ALPHA_BODY_HIDDEN\");\n}\n"},
        )
        s.submit(f"[SC:all_collapsed_tools {http.url('/page')}]", settle=False)
        s.wait_for("done-tools", timeout=20.0)
        snap = s.screen(full=True)
        txt = snap.plain_text()
        if "✗" in txt:
            raise TestFailure(f"Unexpected tool failure '✗' in collapsed run.\n{snap.dump()}")
        if len(http.requests) < 1 or "/page" not in http.requests:
            raise TestFailure(f"Expected local HTTP /page request from web_fetch, got {http.requests!r}.\n{snap.dump()}")
        for hidden in (
            "ALPHA_BODY_HIDDEN",
            "LOCAL_FETCH_OK_1",
            "MOCK_PING_LINE1",
            "MOCK_LIST_ENTRY_1",
        ):
            if hidden in txt:
                raise TestFailure(f"Expected tool output {hidden!r} collapsed by default.\n{snap.dump()}")
        r_sum, sum_line = snap.find_row(r"✓.*▸")
        for expected in ("fetched 1 page", "called mock 2 times"):
            if expected not in sum_line:
                raise TestFailure(f"Expected {expected!r} in grouped summary {sum_line!r}.\n{snap.dump()}")

        # Expand group via click and verify every settled non-diff call collapses cleanly to 1 row
        s.mouse("click", max(2, substring_col(sum_line, "✓") or 3), r_sum)
        expanded = s.screen(full=True)
        exp_txt = expanded.plain_text()
        if "✗" in exp_txt or "⎿" in exp_txt:
            raise TestFailure(f"Expected no failures or expanded bodies when opening group.\n{expanded.dump()}")
        for hidden in (
            "ALPHA_BODY_HIDDEN",
            "LOCAL_FETCH_OK_1",
            "MOCK_PING_LINE1",
            "MOCK_LIST_ENTRY_1",
        ):
            if hidden in exp_txt:
                raise TestFailure(f"Expected {hidden!r} still collapsed per-call after opening group.\n{expanded.dump()}")
        call_rows: list[int] = []
        for call_rx in (
            r"✓\s+grep\b",
            r"✓\s+glob\b",
            r"✓\s+read\b.*alpha\.rs",
            r"✓\s+fetch\b",
            r"✓\s+mock\s+›\s+ping\b",
            r"✓\s+mock\s+›\s+list\b",
        ):
            r_call, _ = expanded.find_row(call_rx)
            call_rows.append(r_call)
        for a, b in zip(call_rows, call_rows[1:]):
            if b - a != 1:
                raise TestFailure(
                    f"Expected all 6 settled non-diff calls to collapse to 1 consecutive row each, got {call_rows}.\n{expanded.dump()}"
                )


def _t1_e3_03(ctx: TestContext) -> None:
    """Grouped reads show single summary with '✓', count, elapsed time, and '▸' chevron."""
    s = ctx.new_session("t1e303")
    s.start(
        size="120x36",
        yolo=True,
        files={f"f{i}.txt": f"CONTENT_F{i}\n" for i in range(4)},
    )
    s.submit("::reads 4", settle=False)
    s.wait_for("4 reads done")
    snap = s.screen(full=True)
    r_sum, line = snap.find_row(r"✓.*read.*4|✓.*4.*read")
    if "▸" not in line or "▾" in line:
        raise TestFailure(f"Expected closed '▸' chevron on grouped summary row {r_sum}: {line!r}.\n{snap.dump()}")
    txt = snap.plain_text()
    for i in range(4):
        if f"f{i}.txt" in txt or f"CONTENT_F{i}" in txt:
            raise TestFailure(f"Expected f{i}.txt hidden behind closed group.\n{snap.dump()}")


def _t1_e3_04(ctx: TestContext) -> None:
    """Mouse click toggles grouped summary '▸' -> '▾', clicks call row to expand, clicks back."""
    s = ctx.new_session("t1e304")
    s.start(
        size="120x36",
        yolo=True,
        files={f"f{i}.txt": f"FILE_BODY_{i}\n" for i in range(3)},
    )
    s.submit("::reads 3", settle=False)
    s.wait_for("3 reads done")
    snap1 = s.screen(full=True)
    r_sum, sum_line = snap1.find_row(r"▸")
    col = max(2, substring_col(sum_line, "✓") or 3)
    s.mouse("click", col, r_sum)

    snap2 = s.screen(full=True)
    r_sum2, sum_line2 = snap2.find_row(r"▾")
    r_call, call_line = snap2.find_row(r"f0\.txt")
    call_col = max(2, substring_col(call_line, "read") or 4)
    s.mouse("click", call_col, r_call)

    snap3 = s.screen(full=True)
    if "FILE_BODY_0" not in snap3.plain_text():
        raise TestFailure(f"Expected FILE_BODY_0 expanded after clicking call row.\n{snap3.dump()}")

    r_sum3, _ = snap3.find_row(r"▾")
    s.mouse("click", col, r_sum3)
    snap4 = s.screen(full=True)
    if "▸" not in snap4.plain_text() or "FILE_BODY_0" in snap4.plain_text():
        raise TestFailure(f"Expected group collapsed back to '▸' on second click.\n{snap4.dump()}")


def _t1_e3_05(ctx: TestContext) -> None:
    """Ctrl+O toggles expand/collapse of tool outputs in fullscreen."""
    s = ctx.new_session("t1e305")
    s.start(size="120x36", yolo=True, scenario=SCENARIO_PATH)
    s.submit("[SC:shell_clean EXPANDED_OUT]", settle=False)
    s.wait_for("shell-clean-done")
    s1 = s.screen(full=True)
    if "EXPANDED_OUT_1" in s1.plain_text():
        raise TestFailure(f"Expected EXPANDED_OUT_1 hidden before Ctrl+O.\n{s1.dump()}")

    s.keys("ctrl+o")
    s2 = s.screen(full=True)
    txt2 = s2.plain_text()
    if "EXPANDED_OUT_1" not in txt2 or "EXPANDED_OUT_2" not in txt2 or "⎿" not in txt2:
        raise TestFailure(f"Expected expanded output with '⎿' after Ctrl+O.\n{s2.dump()}")

    s.keys("ctrl+o")
    s3 = s.screen(full=True)
    if "EXPANDED_OUT_1" in s3.plain_text():
        raise TestFailure(f"Expected EXPANDED_OUT_1 collapsed after second Ctrl+O.\n{s3.dump()}")


def _t1_e4_01(ctx: TestContext) -> None:
    """Running shell tool call animates braille spinner and transitions to '✓' on finish."""
    s = ctx.new_session("t1e401")
    s.start(size="120x36", yolo=True, env={"COLORTERM": "truecolor"})
    s.submit("::shell while [ ! -f .go41 ]; do sleep 0.05; done; echo done41", settle=False)
    s.wait_for(r"[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]\s+shell")
    frames = s.sample_frames(count=6, interval_s=0.09, ansi=True)
    (s.work_dir / ".go41").write_text("1\n")
    s.wait_for("shell finished")

    glyphs = []
    for f in frames:
        for ln in f.plain_rows():
            if re.search(r"\bshell\b", ln) and "✦" not in ln:
                found = [ch for ch in ln if ch in BRAILLE_SPINNER]
                if found:
                    glyphs.append(found[0])
                elif "›" in ln:
                    raise TestFailure(f"Running shell row used static '›' instead of spinner: {ln!r}")
    if len(set(glyphs)) < 2:
        raise TestFailure(f"Expected animated braille spinner across frames, saw glyphs={glyphs!r}")
    done_snap = s.screen(full=True)
    if "✓" not in done_snap.plain_text():
        raise TestFailure(f"Expected '✓' after completion.\n{done_snap.dump()}")


def _t1_e4_02(ctx: TestContext) -> None:
    """In-progress todo item animates braille spinner (never static '▸')."""
    s = ctx.new_session("t1e402")
    s.start(size="120x36", yolo=True, scenario=SCENARIO_PATH, env={"COLORTERM": "truecolor"})
    s.submit("[SC:todo_hold t1:Spin todo item]", settle=False)
    s.wait_for(r"[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]\s+Spin todo item")
    frames = s.sample_frames(count=6, interval_s=0.09, ansi=False)
    s.provider("release", "t1")
    s.wait_for("todo-done")

    glyphs = []
    for f in frames:
        for ln in f.plain_rows():
            if "Spin todo item" in ln and "✦" not in ln:
                found = [ch for ch in ln if ch in BRAILLE_SPINNER]
                if found:
                    glyphs.append(found[0])
                elif "▸" in ln:
                    raise TestFailure(f"Todo in_progress item used static '▸': {ln!r}")
    if len(set(glyphs)) < 2:
        raise TestFailure(f"Expected advancing braille spinner on todo item, saw {glyphs!r}")


_STRIP_WORDS_RX = re.compile(
    r"^\s*[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]\s+(?!\d+(?:\.\d+)?s\s+esc\b)(.+?)\s{2,}(?:\d+m\d+s|\d+(?:\.\d+)?s)\s+esc to interrupt\s*$"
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


def _t1_e4_03(ctx: TestContext) -> None:
    """Live activity strip animates spinner and TrueColor plasma hue shimmer."""
    s = ctx.new_session("t1e403")
    s.start(size="120x36", yolo=True, env={"COLORTERM": "truecolor"})
    s.submit("::hold shimmer-gate", settle=False)
    s.wait_for("holding partial answer")
    s.wait_for(_STRIP_WORDS_RX.pattern)
    frames = s.sample_frames(count=5, interval_s=0.12, ansi=True)
    s.provider("release", "shimmer-gate")
    s.wait_for("released tail")

    spinners = []
    hue_sigs = []
    rgb_counts = []
    sample_shims = []
    for f in frames:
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
            raise TestFailure(f"Live activity strip with non-empty shimmer words not found.\n{f.dump()}")
        ansi_line = f.rows[cand_idx]
        spans = parse_ansi_lines(ansi_line)[0]
        # Exclude the spinner span and elapsed/esc tail spans: inspect only shimmer text [start(1), end(1))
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
    if len(set(spinners)) < 2:
        raise TestFailure(f"Expected spinner animation on activity strip, saw {spinners!r}")
    if len(set(hue_sigs)) < 2:
        raise TestFailure(f"Expected shifting TrueColor shimmer positions across snapshots: {hue_sigs!r}")


def _t1_e4_04(ctx: TestContext) -> None:
    """PLASMA_GLYPHS=ascii animates running tool, todo, and activity strip with '|/-\\'."""
    s = ctx.new_session("t1e404")
    s.start(size="120x36", yolo=True, scenario=SCENARIO_PATH, env={"PLASMA_GLYPHS": "ascii"})
    s.submit("[SC:ascii_running_todo]", settle=False)
    s.wait_for(r"[|/\\-]\s+shell")
    frames = s.sample_frames(count=6, interval_s=0.09, ansi=False)
    (s.work_dir / ".go_ascii").write_text("1\n")
    s.wait_for("ascii-all-done")

    todo_glyphs, shell_glyphs, strip_glyphs = [], [], []
    for f in frames:
        txt = f.plain_text()
        for ch in txt:
            if ch in BRAILLE_SPINNER or ch == "▸":
                raise TestFailure(f"Found non-ASCII spinner/chevron {ch!r} under PLASMA_GLYPHS=ascii.\n{f.dump()}")
        for ln in f.plain_rows():
            if "Ascii task" in ln:
                g = next((c for c in ln.strip() if c in ASCII_SPINNER), None)
                if g:
                    todo_glyphs.append(g)
            if re.search(r"\bshell\b", ln) and "✦" not in ln and ">" not in ln[:3]:
                g = next((c for c in ln.strip() if c in ASCII_SPINNER), None)
                if g:
                    shell_glyphs.append(g)
            if "esc to interrupt" in ln.lower():
                lead = ln.lstrip()
                if lead and lead[0] in ASCII_SPINNER:
                    strip_glyphs.append(lead[0])
    if len(set(todo_glyphs)) < 2 or len(set(shell_glyphs)) < 2 or len(set(strip_glyphs)) < 2:
        raise TestFailure(
            f"Expected ASCII spinner animation: todo={todo_glyphs!r}, shell={shell_glyphs!r}, strip={strip_glyphs!r}"
        )


def _t1_e4_05(ctx: TestContext) -> None:
    """NO_COLOR=1 activity strip has 0 color SGR and bold shimmer sweep."""
    s = ctx.new_session("t1e405")
    s.start(size="120x36", yolo=True, env={"NO_COLOR": "1"})
    s.submit("::hold mono-shim", settle=False)
    s.wait_for("holding partial answer")
    s.wait_for(_STRIP_WORDS_RX.pattern)
    frames = s.sample_frames(count=4, interval_s=0.14, ansi=True)
    s.provider("release", "mono-shim")
    s.wait_for("released tail")

    bold_sigs = []
    for f in frames:
        assert_no_color(f.raw, "T1-E4-05 NO_COLOR=1")
        cand_idx = None
        cand_match = None
        for idx, ln in enumerate(f.plain_rows()):
            m = _STRIP_WORDS_RX.match(ln)
            if m:
                cand_idx = idx
                cand_match = m
                break
        if cand_idx is None or cand_match is None:
            raise TestFailure(f"NO_COLOR activity strip with non-empty shimmer words not found.\n{f.dump()}")
        spans = parse_ansi_lines(f.rows[cand_idx])[0]
        # Exclude the bold spinner span and tail spans: inspect only shimmer text [start(1), end(1))
        shim_spans = _slice_spans(spans, cand_match.start(1), cand_match.end(1))
        bold_sigs.append(tuple((off, txt) for off, sp, txt in shim_spans if sp.bold))
    if not any(bold_sigs):
        raise TestFailure("Expected bold spans within NO_COLOR activity strip shimmer words")
    if len(set(bold_sigs)) < 2:
        raise TestFailure(f"Expected bold shimmer band to shift across frames: {bold_sigs!r}")


def _t1_e5_01(ctx: TestContext) -> None:
    """14x7 half-block morphing orb with transparent bg beside plasma wordmark & metadata."""
    s = ctx.new_session("t1e501")
    s.start(size="120x36", git=True, model="replay/alpha", env={"COLORTERM": "truecolor"})
    time.sleep(0.5)
    snap = s.screen(ansi=True, full=True)
    plain = snap.plain_rows()
    orb_rows = [i for i, ln in enumerate(plain) if any(c in ORB_BLOCKS for c in ln)]
    _, w_line = snap.find_row("plasma")
    w_col = substring_col(w_line, "plasma") or 0
    if not (4 <= len(orb_rows) <= 7) or w_col < 16:
        raise TestFailure(f"Expected 14x7 half-block orb (4..7 active rows, wordmark col>=16), found {len(orb_rows)} rows, w_col={w_col}.\n{snap.dump()}")
    txt = snap.plain_text()
    for expected in ("plasma", "alpha", "main", "/ commands", "@ files", "! shell", "ctrl+s", "ctrl+p", "ctrl+g"):
        if expected not in txt:
            raise TestFailure(f"Welcome intro missing {expected!r}.\n{snap.dump()}")
    # Transparent background: outer leading spaces before orb cells must not carry bg fill
    first_orb_ansi = snap.rows[orb_rows[0]]
    spans = parse_ansi_lines(first_orb_ansi)[0]
    if spans and spans[0].text.startswith("  ") and spans[0].bg is not None:
        raise TestFailure(f"Orb outer whitespace has opaque bg instead of transparent: {spans[0]!r}")


def _t1_e5_02(ctx: TestContext) -> None:
    """Orb + wordmark emit TrueColor green, purple, orange, and core hues + per-letter bold wordmark."""
    s = ctx.new_session("t1e502")
    s.start(size="120x36", env={"COLORTERM": "truecolor"})
    frames = s.sample_frames(count=4, interval_s=0.25, ansi=True)
    hues: set[str] = set()
    wordmark_colored_bold = False
    for f in frames:
        rep = inspect_sgr(f.raw)
        for rgb in rep.rgb_fgs + rep.rgb_bgs:
            h = classify_plasma_hue(rgb)
            if h:
                hues.add(h)
        for idx, ln in enumerate(f.plain_rows()):
            if "plasma" in ln:
                spans = parse_ansi_lines(f.rows[idx])[0]
                letter_spans = [
                    sp for sp in spans if sp.bold and sp.fg and sp.fg[0] == "rgb" and sp.text.strip() in set("plasma")
                ]
                if len(letter_spans) >= 2:
                    wordmark_colored_bold = True
    missing = {"green", "purple", "orange"} - hues
    if missing:
        raise TestFailure(f"Missing plasma emission hues {missing}, observed {hues}")
    if not wordmark_colored_bold:
        raise TestFailure("Expected per-letter colored bold spans on 'plasma' wordmark")


def _t1_e5_03(ctx: TestContext) -> None:
    """Focused empty session animates orb continuously (~15 FPS, >=4 distinct frames in 600ms)."""
    s = ctx.new_session("t1e503")
    s.start(size="120x36", env={"COLORTERM": "truecolor"})
    frames = s.sample_frames(count=5, interval_s=0.15, ansi=True)
    distinct = len({welcome_orb_region(f) for f in frames})
    if distinct < 4:
        raise TestFailure(f"Expected >= 4 distinct orb frames across 600ms, got {distinct}")


def _t1_e5_04(ctx: TestContext) -> None:
    """Orb animates on launch, disappears on prompt submit, and produces 0 idle redraws after settle."""
    s = ctx.new_session("t1e504")
    s.start(size="120x36", env={"COLORTERM": "truecolor"})
    pre = s.sample_frames(count=3, interval_s=0.15, ansi=True)
    if len({welcome_orb_region(f) for f in pre}) < 2:
        raise TestFailure("Expected orb to animate before session starts")

    s.submit("::say session-started", settle=False)
    s.wait_for("session-started")
    time.sleep(0.25)
    post = s.sample_frames(count=4, interval_s=0.33, ansi=True)
    if any(any(c in ORB_BLOCKS for c in f.plain_text()) for f in post):
        raise TestFailure(f"Welcome orb remained visible after session started.\n{post[0].dump()}")
    # Normalize only the blinking composer block cursor ('█' vs ' ') if terminal cursor blinks
    norm_post = {normalize_caret(f.raw) for f in post}
    if len(norm_post) != 1:
        raise TestFailure("Expected 100% identical ANSI frames (excluding cursor blink) across 1s idle window after settle")


def _t1_e5_05(ctx: TestContext) -> None:
    """Orb fallbacks: 44x24 (8x4), 30x20 (1-line), NO_COLOR (░▒▓█), PLASMA_GLYPHS=ascii (.:+*#@)."""
    # (a) 44x24 -> 8x4 mini orb
    s1 = ctx.new_session("t1e505a")
    s1.start(size="44x24", env={"COLORTERM": "truecolor"})
    fa = s1.sample_frames(count=2, interval_s=0.25, ansi=True)
    orb_rows_a = [
        strip_ansi(ln)
        for ln in welcome_orb_region(fa[0]).splitlines()
        if any(c in HALF_BLOCKS for c in strip_ansi(ln))
    ]
    if not (3 <= len(orb_rows_a) <= 5):
        raise TestFailure(f"Expected 8x4 mini orb at 44x24, got {len(orb_rows_a)} rows.\n{fa[0].dump()}")
    if welcome_orb_region(fa[0]) == welcome_orb_region(fa[1]):
        raise TestFailure("Expected 8x4 orb at 44x24 to animate")
    s1.stop()

    # (b) 30x20 -> 1-line mark
    s2 = ctx.new_session("t1e505b")
    s2.start(size="30x20", env={"COLORTERM": "truecolor"})
    fb = s2.sample_frames(count=3, interval_s=0.20, ansi=True)
    if any(c in ORB_BLOCKS for c in fb[0].plain_text()):
        raise TestFailure(f"Expected 1-line mark (no multi-row half-block orb) at 30x20.\n{fb[0].dump()}")
    if not any(m in fb[0].plain_text() for m in ("◈", "◉", "◎")):
        raise TestFailure(f"Expected 1-line animated glyph (◈/◉/◎) at 30x20.\n{fb[0].dump()}")
    if len({welcome_orb_region(f) for f in fb}) < 2:
        raise TestFailure("Expected 1-line mark at 30x20 to animate")
    s2.stop()

    # (c) NO_COLOR=1 -> shaded blocks ░▒▓█, 0 color
    s3 = ctx.new_session("t1e505c")
    s3.start(size="100x30", env={"NO_COLOR": "1"})
    fc = s3.sample_frames(count=2, interval_s=0.25, ansi=True)
    assert_no_color(fc[0].raw, "T1-E5-05c NO_COLOR")
    if not any(c in "░▒▓" for c in strip_ansi(welcome_orb_region(fc[0]))):
        raise TestFailure(f"Expected mono shaded blocks ░▒▓ in welcome orb region under NO_COLOR.\n{fc[0].dump()}")
    if welcome_orb_region(fc[0]) == welcome_orb_region(fc[1]):
        raise TestFailure("Expected NO_COLOR mono orb to animate")
    s3.stop()

    # (d) PLASMA_GLYPHS=ascii -> .:+*#@ orb
    s4 = ctx.new_session("t1e505d")
    s4.start(size="100x30", env={"PLASMA_GLYPHS": "ascii"})
    fd = s4.sample_frames(count=2, interval_s=0.25, ansi=True)
    if any(c in HALF_BLOCKS or c in MONO_ORB_BLOCKS for c in fd[0].plain_text()):
        raise TestFailure(f"Found Unicode block glyphs in PLASMA_GLYPHS=ascii.\n{fd[0].dump()}")
    orb_rows_d = [strip_ansi(ln) for ln in welcome_orb_region(fd[0]).splitlines()]
    orb_hits_d = [ln for ln in orb_rows_d if any(c in "*#@" for c in ln[1:15])]
    if len(orb_hits_d) < 2:
        raise TestFailure(f"Expected ASCII density orb chars in cols 1..15 in PLASMA_GLYPHS=ascii.\n{fd[0].dump()}")
    if welcome_orb_region(fd[0]) == welcome_orb_region(fd[1]):
        raise TestFailure("Expected ASCII orb to animate")
    s4.stop()


def _t1_e6_01(ctx: TestContext) -> None:
    """PLASMA_COLOR=256 uses xterm-256 (38;5;/48;5;) and zero TrueColor (38;2;/48;2;)."""
    s = ctx.new_session("t1e601")
    s.start(size="120x36", yolo=True, env={"PLASMA_COLOR": "256"})
    time.sleep(0.3)
    w = s.grab_fast(ansi=True)
    rep_w = inspect_sgr(w.raw)
    if rep_w.has_truecolor() or not rep_w.has_256():
        raise TestFailure(
            f"Welcome screen under PLASMA_COLOR=256: 256={len(rep_w.c256_fgs)}, rgb={len(rep_w.rgb_fgs)}"
        )
    s.submit("::hold g256", settle=False)
    s.wait_for("holding partial answer")
    live = s.grab_fast(ansi=True)
    s.provider("release", "g256", sticky=True)
    s.wait_for("released tail")
    rep_l = inspect_sgr(live.raw)
    if rep_l.has_truecolor() or not rep_l.has_256():
        raise TestFailure(
            f"Live strip under PLASMA_COLOR=256: 256={len(rep_l.c256_fgs)}, rgb={len(rep_l.rgb_fgs)}"
        )


def _t1_e6_02(ctx: TestContext) -> None:
    """PLASMA_COLOR=16 uses 16-color SGR only and zero 38;2; or 38;5;."""
    s = ctx.new_session("t1e602")
    s.start(size="120x36", yolo=True, env={"PLASMA_COLOR": "16"})
    time.sleep(0.3)
    w = s.grab_fast(ansi=True)
    rep_w = inspect_sgr(w.raw)
    if rep_w.has_truecolor() or rep_w.has_256() or not rep_w.has_16():
        raise TestFailure(
            f"Welcome under PLASMA_COLOR=16: 16={len(rep_w.c16_fgs)}, 256={len(rep_w.c256_fgs)}, rgb={len(rep_w.rgb_fgs)}"
        )
    s.submit("::hold g16", settle=False)
    s.wait_for("holding partial answer")
    live = s.grab_fast(ansi=True)
    s.provider("release", "g16", sticky=True)
    s.wait_for("released tail")
    rep_l = inspect_sgr(live.raw)
    if rep_l.has_truecolor() or rep_l.has_256() or not rep_l.has_16():
        raise TestFailure(
            f"Live under PLASMA_COLOR=16: 16={len(rep_l.c16_fgs)}, 256={len(rep_l.c256_fgs)}, rgb={len(rep_l.rgb_fgs)}"
        )


def _t1_e6_03(ctx: TestContext) -> None:
    """PLASMA_BACKGROUND=light uses WCAG >= 4.5:1 dark-on-light contrast on #ffffff."""
    s = ctx.new_session("t1e603")
    s.start(
        size="120x36",
        yolo=True,
        scenario=SCENARIO_PATH,
        env={"COLORTERM": "truecolor", "PLASMA_BACKGROUND": "light"},
    )
    time.sleep(0.3)
    w = s.grab_fast(ansi=True)
    # Check plasma wordmark RGB contrast >= 4.5 on white
    _, w_plain = w.find_row("plasma")
    w_idx = w.plain_rows().index(w_plain)
    wordmark_checked = 0
    for sp in parse_ansi_lines(w.rows[w_idx])[0]:
        if sp.fg and sp.fg[0] == "rgb" and sp.text.strip() in set("plasma") and sp.bold:
            wordmark_checked += 1
            cr = contrast_ratio(sp.fg[1:], (255, 255, 255))
            if cr < 4.5:
                raise TestFailure(f"Wordmark color {sp.fg[1:]} has contrast {cr:.2f} < 4.5 on #ffffff")
    if wordmark_checked < 1:
        raise TestFailure(f"Expected >= 1 RGB wordmark span inspected for light contrast.\n{w.dump()}")

    s.submit("[SC:bold_prose]", settle=False)
    s.wait_for("Bold")
    s.submit("::shell echo hi", settle=False)
    s.wait_for("shell finished")
    snap = s.screen(ansi=True, full=True)
    strong_checked = 0
    prompt_checked = 0
    done_checked = 0
    for idx, ln in enumerate(snap.plain_rows()):
        spans = parse_ansi_lines(snap.rows[idx])[0]
        if "Bold" in ln:
            for sp in spans:
                if "Bold" in sp.text and sp.fg and sp.fg[0] == "rgb":
                    strong_checked += 1
                    cr = contrast_ratio(sp.fg[1:], (255, 255, 255))
                    if cr < 4.5:
                        raise TestFailure(f"ProseStrong color {sp.fg[1:]} contrast {cr:.2f} < 4.5 on white")
        if "✦" in ln:
            for sp in spans:
                if sp.fg and sp.fg[0] == "rgb" and sp.text.strip():
                    prompt_checked += 1
                    cr = contrast_ratio(sp.fg[1:], (255, 255, 255))
                    if cr < 4.5:
                        raise TestFailure(f"Prompt color {sp.fg[1:]} contrast {cr:.2f} < 4.5 on white")
        if "✓" in ln:
            for sp in spans:
                if "✓" in sp.text and sp.fg and sp.fg[0] == "rgb":
                    done_checked += 1
                    cr = contrast_ratio(sp.fg[1:], (255, 255, 255))
                    if cr < 4.5:
                        raise TestFailure(f"Done status color {sp.fg[1:]} contrast {cr:.2f} < 4.5 on white")
    if strong_checked < 1 or prompt_checked < 1 or done_checked < 1:
        raise TestFailure(
            f"Expected >= 1 RGB span checked per role (strong={strong_checked}, prompt={prompt_checked}, done={done_checked}).\n{snap.dump()}"
        )


def _t1_e6_04(ctx: TestContext) -> None:
    """PLASMA_GLYPHS=ascii renders every UI surface in pure 7-bit ASCII (zero Unicode UI chrome)."""
    s = ctx.new_session("t1e604")
    s.start(
        size="100x32",
        yolo=True,
        scenario=SCENARIO_PATH,
        files={"f0.txt": "a\n", "f1.txt": "b\n"},
        env={"PLASMA_GLYPHS": "ascii"},
    )
    time.sleep(0.2)
    w = s.grab_fast()
    s.submit("::say # Title", settle=False)
    s.wait_for("Title")
    s.submit("::reads 2", settle=False)
    s.wait_for("2 reads done")
    s.submit("[SC:hold_ascii g_asc]", settle=False)
    s.wait_for("holding ascii")
    live = s.grab_fast()
    s.provider("release", "g_asc", sticky=True)
    s.wait_for("released ascii")
    settled = s.screen(full=True)

    for label, snap in (("welcome", w), ("live", live), ("settled", settled)):
        for ch in snap.plain_text():
            if ord(ch) > 127:
                raise TestFailure(
                    f"Non-ASCII char {ch!r} (U+{ord(ch):04X}) found in {label} under PLASMA_GLYPHS=ascii.\n{snap.dump()}"
                )


def _t1_e6_05(ctx: TestContext) -> None:
    """--inline mode: alternate_on==0, tight collapsed read stack, /exit cleans viewport."""
    s = ctx.new_session("t1e605")
    s.start(
        size="100x30",
        inline=True,
        yolo=True,
        files={f"f{i}.txt": f"line {i}\n" for i in range(3)},
    )
    info = s.pane_info()
    if info["alt"]:
        raise TestFailure(f"Inline mode entered alternate screen: {info}")
    s.submit("::reads 3", settle=False)
    s.wait_for("3 reads done", history=True)
    snap = s.screen(scrollback=True, full=True)
    read_rows = [i for i, ln in enumerate(snap.plain_rows()) if re.search(r"read\b.*f[0-2]\.txt", ln)]
    if len(read_rows) < 3:
        raise TestFailure(f"Expected 3 read rows in inline mode, got {read_rows}.\n{snap.dump()}")
    for a, b in zip(read_rows, read_rows[1:]):
        if b - a != 1:
            raise TestFailure(f"Expected tight inline read stacking (0 blank rows), got {read_rows}.\n{snap.dump()}")

    s.submit("/exit", settle=False)
    deadline = time.monotonic() + 8.0
    while time.monotonic() < deadline:
        info = s.pane_info()
        if info["dead"]:
            break
        time.sleep(0.05)
    else:
        raise TestFailure("/exit did not terminate inline plasma process")
    if info["status"] != "0":
        raise TestFailure(f"Expected exit status 0 on /exit, got {info['status']}")
    post_exit = s.grab_fast()
    post_txt = post_exit.plain_text()
    for chrome in ("╭", "╰", "alpha"):
        if chrome in post_txt:
            raise TestFailure(
                f"Expected inline composer/status chrome {chrome!r} erased after /exit.\n{post_exit.dump()}"
            )


TESTS: list[TestCase] = [
    TestCase("T1-E1-01", 1, "E1", "Tight ToolRun single-line stacking", _t1_e1_01),
    TestCase("T1-E1-02", 1, "E1", "Blank separation around multi-line edit diff", _t1_e1_02),
    TestCase("T1-E1-03", 1, "E1", "TAIL_GAP = 1 above composer", _t1_e1_03),
    TestCase("T1-E1-04", 1, "E1", "Compact code fences (with/without language)", _t1_e1_04),
    TestCase("T1-E1-05", 1, "E1", "Wrapped table without mid-body dividers", _t1_e1_05),
    TestCase("T1-E2-01", 1, "E2", "Wrapped user prompt hanging indent", _t1_e2_01),
    TestCase("T1-E2-02", 1, "E2", "Left-aligned H1/H2 headings with trailing rule", _t1_e2_02),
    TestCase("T1-E2-03", 1, "E2", "Unified left rail across prompt/reasoning/prose/notice", _t1_e2_03),
    TestCase("T1-E2-04", 1, "E2", "Unified left rail across tool calls and diffs", _t1_e2_04),
    TestCase("T1-E2-05", 1, "E2", "Unified left rail across welcome, todo, activity strip", _t1_e2_05),
    TestCase("T1-E3-01", 1, "E3", "Default compact mode collapses model shell stdout", _t1_e3_01),
    TestCase("T1-E3-02", 1, "E3", "Non-diff model tools (grep/glob/read/web_fetch/mcp) collapse", _t1_e3_02),
    TestCase("T1-E3-03", 1, "E3", "Grouped summary shows ✓, count, and closed ▸ chevron", _t1_e3_03),
    TestCase("T1-E3-04", 1, "E3", "Mouse click expands/collapses summary and call rows", _t1_e3_04),
    TestCase("T1-E3-05", 1, "E3", "Ctrl+O expands and collapses tool outputs", _t1_e3_05),
    TestCase("T1-E4-01", 1, "E4", "Running shell tool animates braille spinner", _t1_e4_01),
    TestCase("T1-E4-02", 1, "E4", "In-progress todo item animates braille spinner", _t1_e4_02),
    TestCase("T1-E4-03", 1, "E4", "Live activity strip animates spinner and TrueColor shimmer", _t1_e4_03),
    TestCase("T1-E4-04", 1, "E4", "ASCII tier animates tool, todo, and strip with |/-\\", _t1_e4_04),
    TestCase("T1-E4-05", 1, "E4", "NO_COLOR activity strip emits zero color + bold shimmer", _t1_e4_05),
    TestCase("T1-E5-01", 1, "E5", "14x7 transparent-bg half-block orb + metadata", _t1_e5_01),
    TestCase("T1-E5-02", 1, "E5", "Plasma emission hues + per-letter bold wordmark", _t1_e5_02),
    TestCase("T1-E5-03", 1, "E5", "Focused welcome orb animates ~15 FPS", _t1_e5_03),
    TestCase("T1-E5-04", 1, "E5", "Orb disappears on prompt and 0 idle ticks after settle", _t1_e5_04),
    TestCase("T1-E5-05", 1, "E5", "Orb 8x4, 1-line, NO_COLOR mono, and ASCII fallbacks", _t1_e5_05),
    TestCase("T1-E6-01", 1, "E6", "PLASMA_COLOR=256 SGR verification", _t1_e6_01),
    TestCase("T1-E6-02", 1, "E6", "PLASMA_COLOR=16 SGR verification", _t1_e6_02),
    TestCase("T1-E6-03", 1, "E6", "PLASMA_BACKGROUND=light WCAG >= 4.5:1 contrast", _t1_e6_03),
    TestCase("T1-E6-04", 1, "E6", "PLASMA_GLYPHS=ascii pure 7-bit ASCII chrome", _t1_e6_04),
    TestCase("T1-E6-05", 1, "E6", "Inline mode contract and clean /exit", _t1_e6_05),
]
