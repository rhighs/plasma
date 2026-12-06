# Benchmarks

Recorded measurements and commands for checking performance before and after changes to hot paths.

| Command | What it verifies |
| --- | --- |
| `cargo test -p plasma-tui --test idle` | Confirms the TUI schedules zero idle repaints (wall-clock frame-time and RSS gates were removed because thresholds vary by host). |
| `cargo test -p plasma-tui --test perf_2000 -- --nocapture` | Verifies zero re-wraps on typing and scrolling and 1 tail re-wrap per streaming delta across a 2,000-message session in full and compact modes, printing frame timings. |
| `cargo test -p plasma-kernel --test prompt -- --nocapture` | Measures the first-request prompt prefix (including always-on `board` and `todo`, plus macOS `monitor`) and enforces the `<= 1,780`-token budget (`<= 1,930` on macOS, `<= 390` for the system prompt alone). |

## Rust TUI

**Test machine:** Apple M4, 16 GB RAM, macOS 26.5.2, rustc 1.93.1 (`rust-toolchain.toml`), release profile.

Recorded by replaying 400 `session.text.delta` events (2 seconds at 200 deltas/s) from `crates/plasma-tui-core/testdata/events/stream.jsonl` into a 10,000-line session at 120 columns. Frame time measures rendering-thread CPU time (`CLOCK_THREAD_CPUTIME_ID`) across the reducer, layout/commit plan, and ratatui draw into a 120x40 `TestBackend`. Idle figures come from a fullscreen release client running 3 seconds idle in a PTY after one reply.

| Metric | Measured (release) |
| --- | --- |
| Replay frame CPU p50 / p99 (cached render path) | 0.40-0.42 ms / 0.60-0.61 ms |
| Fullscreen frame CPU p50 / p99 (cached rows) | 0.38-0.40 ms / 0.57-0.60 ms |
| Replay RSS (10,000 transcript lines) | 19 MiB (17 MiB fullscreen cached rows) |
| Fullscreen idle RSS (client in PTY) | 11 MiB |
| Fullscreen idle CPU (3 s window) | 0.3% (resolution floor of `ps`) |
| Terminal bytes written while idle | 0 |
| Idle repaints | 0 (`an_idle_connected_client_schedules_no_render`) |
| Live blocks during streaming | 1 (open turn only) |
| Retained blocks | 201 (`MESSAGE_WINDOW` 200 + 4 cap) |

Caveat: frame timing covers the reducer, layout/commit plan, and ratatui draw into an in-memory buffer. It excludes terminal I/O and GPU rasterization by the host terminal emulator.

## Large session frames (2,000 messages)

`crates/plasma-tui/tests/perf_2000.rs` exercises fullscreen transcript layout, wrapping, and rendering against a 2,000-message session (alternating user prompts, multi-tool runs, fenced Rust code blocks, and a live streaming tail at 100x40). In both `full` and `compact` tool modes, it enforces:

- **Typing frames**: 0 re-wraps of unchanged transcript items.
- **Scroll frames**: 0 re-wraps of unchanged transcript items.
- **Streaming delta frames**: exactly 1 tail-item re-wrap per incoming `session.text.delta` event.

Run `cargo test -p plasma-tui --test perf_2000 -- --nocapture` to print initial open/measure latency and per-stage frame timings (`update`, `blocks`, `sequence`, `measure`, `view`) on your host.

## First-request prompt prefix

The prefix covers everything sent ahead of the first user turn: system prompt, environment block, and built-in tool schemas (including always-on `board` and `todo`, plus `monitor` on macOS). Every step resends it, so keeping it small lowers both latency and token bills. Estimates use `bytes.div_ceil(4)` in an empty project without user `AGENTS.md` files (`crates/plasma-kernel/tests/prompt.rs`).

| Prefix component | Current tokens (`bytes / 4`) | Budget |
| --- | --- | --- |
| System prompt, environment, and date | 303 | <= 390 |
| Built-in tool descriptions and JSON schemas (core tools, Exa `web_search`, `agent`, `board`, `todo`) | ~1,373 (1,528 on macOS with `monitor`) | - |
| **Total** | **~1,676 (1,831 on macOS)** | **<= 1,780 (<= 1,930 on macOS)** |

On macOS, `tests/prompt.rs` adds 150 tokens of budget headroom for the macOS-only `monitor` tool (`1,780 + 150 = 1,930`). Setting `[web.search] provider = "none"` trims ~85 tokens by omitting the `web_search` tool schema.

## Total request tokens per turn

Because each step resends prefix plus conversation history, turn cost is the sum across all step requests. The four-step scenario reads a file, greps, edits, runs a shell command, and answers (5 requests with signed thinking). The subagent scenario delegates grep work to a child agent (2 parent + 2 child requests). Both use a workspace with a two-line `AGENTS.md`.

| Component (summed across turn) | Four-step | Subagent |
| --- | --- | --- |
| System: base prompt | 1,510 | 1,208 |
| System: environment block (cwd, OS, git, date) | 160 | 128 |
| System: instruction headers and separators | 20 | 16 |
| System: user `AGENTS.md` and agent prompt text | 75 | 94 |
| Tools: read, write, edit, glob, grep, shell, question | 2,305 | 1,288 |
| Tools: `agent` | 855 | 342 |
| History: IDs, roles, wrappers | 755 | 149 |
| History: reasoning replay (thinking + signature) | 726 | 0 |
| History: grep result | 363 | 104 |
| History: remaining payloads (prompts, text, inputs, results) | 1,152 | 101 |
| **Total** | **7,921** | **3,430** |

On the Anthropic wire, Plasma places `cache_control` breakpoints on the tools, system prompt, and last two user messages, turning prior context into cache reads once it meets the provider's minimum cacheable length. Note that `bytes / 4` slightly overestimates raw token counts because providers tokenize JSON wrapper syntax more compactly than plain prose.
