from __future__ import annotations

import json
import re
from pathlib import Path

SC_RE = re.compile(r"\[SC:([A-Za-z0-9_.-]+)(?:\s+([^\]]*))?\]")

def _extract_sc(text: str) -> tuple[str | None, str]:
    m = SC_RE.search(text or "")
    if not m:
        return None, ""
    return m.group(1), (m.group(2) or "").strip()

def plan(req):
    if "for a status strip" in req.system and ".shimmer" in req.last_user:
        return [ops.text("checking the replay output")]
    sc, arg = _extract_sc(req.last_user)
    if sc is None:
        return None

    k = req.k

    if sc == "opencode_reasoning":
        if k == 0:
            fixture = Path(__file__).resolve().parents[3] / "crates/plasma-provider/tests/fixtures/openai_chat_opencode_go.sse"
            return [("fixture", fixture)]
        return [ops.text("Fixture replay complete.")]

    if sc == "fence_rust":
        return [ops.text("```rust\nfn main() {}\n```\n")]

    if sc == "fence_plain":
        return [ops.text("```\nplain_line\n```\n")]

    if sc == "fences_empty":
        return [ops.text("```\n```\n\n```python\n```\n\nfences-empty-done\n")]

    if sc == "fence_long":
        return [
            ops.text(
                '```rust\nlet very_long_identifier_name = "this_exceeds_fifty_columns_easily_without_wrapping";\n```\n'
            )
        ]

    if sc == "table_wrapped":
        return [
            ops.text(
                "| Name | Notes |\n"
                "|---|---|\n"
                "| alpha | long description that wraps across multiple lines in table cell |\n"
                "| beta | second long description wrapping across lines |\n"
                "| gamma | third row |\n"
            )
        ]

    if sc == "table_narrow":
        return [
            ops.text(
                "| ColA | ColB | ColC |\n"
                "|---|---|---|\n"
                "| value_one_wraps | value_two_wraps | v3 |\n"
                "| row2_a | row2_b | row2_c |\n"
            )
        ]

    if sc == "headings_left":
        return [ops.text("# Heading One\n\nBody one.\n\n## Heading Two\n\nBody two.\n")]

    if sc == "headings_narrow":
        return [ops.text("# H1 Narrow\n\nProse line.\n\n## H2 Narrow\n")]

    if sc == "headings_wide":
        return [ops.text("# Wide H1\n\nWide prose paragraph.\n\n## Wide H2\n")]

    if sc == "heading_long":
        return [ops.text("# This Heading Exceeds Forty Columns By Far\n")]

    if sc == "bold_prose":
        return [ops.text("Here is **Bold** prose.\n")]

    if sc == "shell_clean":
        marker = arg or "CLEAN_OUT"
        if k == 0:
            return [ops.tool("shell", {"command": f'printf "%s_%s\\n" {marker} 1 {marker} 2'})]
        return [ops.text("shell-clean-done")]

    if sc == "shell_clean_ab":
        if k == 0:
            return [ops.tool("shell", {"command": 'printf "%s_%s\\n" OUT A OUT B'})]
        return [ops.text("shell-clean-done")]

    if sc == "hold_ascii":
        gate = arg or "ascii_gate"
        if k == 0:
            return [ops.text("holding ascii ", chunk=7), ops.hold(gate), ops.text("released ascii")]
        return [ops.text("after hold ascii")]

    if sc == "single_edit":
        if k == 0:
            return [ops.tool("edit", {"path": "app.rs", "old": "old", "new": "new"})]
        return [ops.text("edit finished")]

    if sc == "read_edit_read":
        if k == 0:
            return [
                ops.tool("read", {"path": "b.txt"}),
                ops.tool("edit", {"path": "a.txt", "old": "old", "new": "new"}),
                ops.tool("read", {"path": "b.txt"}),
            ]
        return [ops.text("edited")]

    if sc == "mixed_run":
        if k == 0:
            return [
                ops.tool("read", {"path": "a.txt"}),
                ops.tool("read", {"path": "b.txt"}),
                ops.tool("edit", {"path": "a.txt", "old": "x", "new": "y"}),
                ops.tool("read", {"path": "c.txt"}),
                ops.tool("read", {"path": "b.txt"}),
            ]
        return [ops.text("mixed-run")]

    if sc == "todo_hold":
        parts = arg.split(":", 1) if arg else []
        gate = parts[0] if parts and parts[0] else "g1"
        title = parts[1] if len(parts) > 1 else "Audit rails"
        if k == 0:
            return [
                ops.tool(
                    "todo",
                    {
                        "action": "set",
                        "steps": [{"id": "1", "title": title, "status": "in_progress"}],
                    },
                )
            ]
        if k == 1:
            return [ops.text("working ", chunk=8), ops.hold(gate), ops.text("todo-done")]
        return [ops.text("todo-done")]

    if sc == "all_collapsed_tools":
        url = arg
        if k == 0:
            return [
                ops.tool("grep", {"pattern": "fn", "path": "."}),
                ops.tool("glob", {"pattern": "*.rs"}),
                ops.tool("read", {"path": "alpha.rs"}),
                ops.tool("web_fetch", {"url": url}),
                ops.tool("mcp__mock__ping", {"msg": "hi"}),
                ops.tool("mcp__mock__list", {"path": "."}),
            ]
        return [ops.text("done-tools")]

    if sc == "ascii_running_todo":
        if k == 0:
            return [
                ops.tool(
                    "todo",
                    {
                        "action": "set",
                        "steps": [{"id": "1", "title": "Ascii task", "status": "in_progress"}],
                    },
                )
            ]
        if k == 1:
            return [
                ops.tool(
                    "shell",
                    {"command": "while [ ! -f .go_ascii ]; do sleep 0.05; done; echo ascii_done"},
                )
            ]
        return [ops.text("ascii-all-done")]

    if sc == "concurrent_spin":
        if k == 0:
            return [
                ops.tool(
                    "todo",
                    {
                        "action": "set",
                        "steps": [{"id": "1", "title": "Concurrent task", "status": "in_progress"}],
                    },
                )
            ]
        if k == 1:
            return [
                ops.tool(
                    "shell",
                    {"command": "while [ ! -f .go_conc ]; do sleep 0.05; done; echo c1"},
                ),
                ops.tool(
                    "shell",
                    {"command": "while [ ! -f .go_conc ]; do sleep 0.05; done; echo c2"},
                ),
            ]
        if k == 2:
            return [ops.text("holding ", chunk=8), ops.hold("conc"), ops.text("conc-done")]
        return [ops.text("conc-done")]

    if sc == "slow_stream_args":
        if k == 0:
            return [
                ops.raw(
                    {
                        "choices": [
                            {
                                "index": 0,
                                "delta": {
                                    "tool_calls": [
                                        {
                                            "index": 0,
                                            "id": "call_slow_stream_1",
                                            "type": "function",
                                            "function": {"name": "shell", "arguments": ""},
                                        }
                                    ]
                                },
                            }
                        ]
                    }
                ),
                ops.raw(
                    {
                        "choices": [
                            {
                                "index": 0,
                                "delta": {
                                    "tool_calls": [
                                        {"index": 0, "function": {"arguments": "{\"comm"}}
                                    ]
                                },
                            }
                        ]
                    }
                ),
                ops.hold("stream_arg"),
                ops.raw(
                    {
                        "choices": [
                            {
                                "index": 0,
                                "delta": {
                                    "tool_calls": [
                                        {
                                            "index": 0,
                                            "function": {
                                                "arguments": 'and": "echo streamed_ok"}'
                                            },
                                        }
                                    ]
                                },
                            }
                        ]
                    }
                ),
                ops.finish("tool_calls"),
            ]
        return [ops.text("stream-arg-done")]

    if sc == "t3_combo_turn":
        if k == 0:
            return [
                ops.tool(
                    "todo",
                    {
                        "action": "set",
                        "steps": [{"id": "1", "title": "Combo step", "status": "in_progress"}],
                    },
                )
            ]
        if k == 1:
            return [
                ops.tool("read", {"path": "f0.txt"}),
                ops.tool("read", {"path": "f1.txt"}),
            ]
        if k == 2:
            return [
                ops.hold("t3_gate"),
                ops.text("# Heading\n\n| A | B |\n|---|---|\n| x | y |\n\nt3-combo-done"),
            ]
        return [ops.text("t3-combo-done")]

    if sc == "t4_01_turn1":
        if not req.tools:
            return [ops.text("investigating workspace bug")]
        if k == 0:
            return [
                ops.tool(
                    "todo",
                    {
                        "action": "set",
                        "steps": [{"id": "1", "title": "Investigate bug", "status": "in_progress"}],
                    },
                )
            ]
        if k == 1:
            return [
                ops.tool("grep", {"pattern": "pub fn add", "path": "src"}),
                ops.tool("glob", {"pattern": "**/*.rs"}),
                ops.tool("read", {"path": "src/lib.rs"}),
                ops.tool("read", {"path": "src/main.rs"}),
                ops.tool("read", {"path": "Cargo.toml"}),
            ]
        if k == 2:
            return [
                ops.hold("t4_1"),
                ops.text(
                    "# Root Cause\n\nFound bug in `add`.\n\n## Summary\n\n"
                    "```rust\npub fn add(a: i32, b: i32) -> i32 { a + b }\n```\n\n"
                    "| File | Status | Notes |\n"
                    "|---|---|---|\n"
                    "| src/lib.rs | buggy | wrong operator used across multiple calls |\n"
                    "| src/main.rs | ok | caller expects sum |\n"
                    "| Cargo.toml | ok | metadata intact |\n\n"
                    "t401-turn1-done"
                ),
            ]
        return [ops.text("t401-turn1-done")]

    if sc == "t4_01_turn2":
        if k == 0:
            return [
                ops.tool("edit", {"path": "src/lib.rs", "old": "a - b", "new": "a + b"}),
                ops.tool("shell", {"command": "echo FAIL_STDERR >&2; exit 101"}),
            ]
        if k == 1:
            return [ops.tool("shell", {"command": "echo cargo_test_ok"})]
        return [ops.text("t401-turn2-done")]

    if sc == "t4_02_turn":
        if k == 0:
            return [
                ops.tool("read", {"path": "app.py"}),
                ops.tool("grep", {"pattern": "hello", "path": "."}),
                ops.tool("read", {"path": "app.py"}),
                ops.tool("grep", {"pattern": "app", "path": "."}),
            ]
        return [
            ops.text(
                "```\nplain_inline_code\n```\n\n"
                "| Key | Val |\n|---|---|\n"
                "| k1 | v1 wrapped cell text for density |\n"
                "| k2 | v2 |\n\n"
                "inline-turn-done"
            )
        ]

    if sc == "t4_03_perm":
        if k == 0:
            return [ops.tool("shell", {"command": 'printf "PERM_OUT_%s\\n" SEARCH_TARGET'})]
        return [ops.text("perm-turn-done")]

    if sc == "t4_04_turn":
        if not req.tools:
            return [ops.text("testing code")]
        if k == 0:
            return [
                ops.tool(
                    "todo",
                    {
                        "action": "set",
                        "steps": [{"id": "1", "title": "Ascii work", "status": "in_progress"}],
                    },
                )
            ]
        if k == 1:
            return [
                ops.tool(
                    "shell",
                    {"command": "while [ ! -f .go_t404 ]; do sleep 0.05; done; echo t404_ok"},
                )
            ]
        if k == 2:
            return [
                ops.tool("read", {"path": "f0.txt"}),
                ops.tool("read", {"path": "f1.txt"}),
                ops.tool("read", {"path": "f2.txt"}),
            ]
        return [
            ops.text(
                "# Check\n\n## Details\n\n"
                "| Col1 | Col2 |\n|---|---|\n"
                "| a | long cell value wrapping |\n"
                "| b | ok |\n\n"
                "t404-done"
            )
        ]

    if sc == "t4_05_review":
        url = arg
        if k == 0:
            return [
                ops.tool("mcp__mock__ping", {"msg": "review"}),
                ops.tool("web_fetch", {"url": url}),
                ops.tool("read", {"path": "readme.md"}),
                ops.tool("edit", {"path": "readme.md", "old": "OLD_TEXT", "new": "NEW_TEXT"}),
            ]
        return [
            ops.text(
                "# Wide Review\n\n## Findings\n\n"
                + ("Review prose sentence spanning wide columns cleanly. " * 3)
                + "\n\nwide-review-done"
            )
        ]

    if sc == "t4_06_turn1":
        if k == 0:
            return [
                ops.tool("read", {"path": "f0.txt"}),
                ops.tool("read", {"path": "f1.txt"}),
                ops.tool("read", {"path": "f2.txt"}),
            ]
        return [ops.text("# Turn One\n\n```rust\nlet x = 1;\n```\n\nturn1-complete")]

    return None
