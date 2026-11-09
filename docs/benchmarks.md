# Benchmarks

Repeatable measurements. Run them again before and after a change to a measured path.

| Command | Measures |
|---|---|
| `cargo test --release -p plasma-tui --test replay_bench -- --nocapture` | Rust TUI: frame time during a recorded 200-delta/s stream into a 10,000-line transcript, resident memory, render-queue bounds, and idle repaints |
| `python3 -I script/smoke/plasma-rust-smoke.py` | The all-Rust `plasma` end to end in a real PTY against a mock OpenAI-compatible cell: launch, stream, approve, allow-always, `!shell`, interrupt, quit, terminal restore, registration cleanup. It prints the time to the first answer. |

## Rust TUI

**Machine.** Apple M4, 16 GB, macOS 26.5.2, rustc 1.93.1 (`rust-toolchain.toml`), release profile. Measured on 2026-10-24.

**Method.** `crates/plasma-tui/tests/replay_bench.rs` loads a session whose committed history is 10,000 rendered lines at 120 columns. It then replays 400 `session.text.delta` events (2 s at 200 deltas/s) built from the recorded stream `crates/plasma-tui-core/testdata/events/stream.jsonl`. Each delta runs the reducer, the commit plan and one draw into a 120×40 ratatui `TestBackend`. A frame is that whole pass, measured as the CPU time of the rendering thread (`CLOCK_THREAD_CPUTIME_ID`), so preemption by other processes on a loaded machine does not count against it; the wall-clock p50 and p99 are printed beside it. `cargo test` builds with an optimized test profile (`opt-level = 1` for the workspace, `3` for dependencies, debug assertions on), so `cargo test --workspace` enforces the same budget as the release run. RSS is the test process itself, read with `ps -o rss` on macOS and `/proc/self/statm` on Linux. The test fails when frame p99 exceeds 16.6 ms or RSS exceeds 80 MiB, so CI enforces the budget.

| Measure | Budget | Result (3 release runs) |
|---|---|---|
| Frame p50 | — | 0.67–0.78 ms |
| Frame p99 | ≤ 16.6 ms (one 60 Hz frame) | 1.33–2.17 ms |
| RSS with a 10,000-line transcript | < 80 MiB | 20 MiB |
| Live blocks during the stream | 1 (only the open turn) | 1 |
| Retained blocks | ≤ 204 (`MESSAGE_WINDOW` 200 + 4) | 201 |
| Idle repaints | 0 | 0: `an_idle_connected_client_schedules_no_render` checks that an idle client schedules no repaint on a timer tick, that a running turn does, and that it stops again after `session.idle` |
| Cold start to interactive after the server is ready | < 300 ms | 2–13 ms from the handshake to the first frame (`tui.log` `interactive Nms after handshake`, measured with the former TypeScript-driven smoke). The whole launch, CLI and server startup included, took 724–933 ms to the first prompt (first 3 runs). Measured on 2026-10-25 over 9 smoke runs of the release binary. |

All recorded budgets pass. Limits of these numbers:

- The frame time covers the reducer, the plan and the ratatui draw into a memory buffer. It does not include the terminal's own write and paint of the bytes.
- The RSS is the bench process with the transcript in memory. A running `plasma-tui` connected to a server sat at 15 MiB while idle in the PTY smoke (`an idle client renders nothing and stays small`, budget 80 MiB), with a short transcript.

### Before and after the `rust-tui` branch

Same machine, measured on 2026-10-25. "Before" is `origin/main` (`a0efa1ade4`); "after" is this branch with the render-path changes (`522668f12c`, `26e92d0e04`, `d70a78473b`) and the per-message block cache. Each replay row is 3 release runs of one test alone (`cargo test --release -p plasma-tui --test replay_bench <name> -- --test-threads=1`), so RSS is that test's process only. Idle is the PTY smoke's `an idle client renders nothing and stays small` step: a fullscreen release client, 3 s idle after a reply, CPU from `ps` time.

| Measure | Before (`origin/main`) | After (this branch) |
|---|---|---|
| Replay frame CPU p50 | 0.63–0.68 ms | 0.40–0.42 ms |
| Replay frame CPU p99 | 1.05–1.16 ms | 0.60–0.61 ms |
| Replay RSS | 19–20 MiB | 19 MiB |
| Fullscreen frame p50 / p99 (cached rows) | no fullscreen bench on `origin/main` | 0.38–0.40 ms / 0.57–0.60 ms, RSS 17 MiB |
| Fullscreen idle CPU, 3 s | 0.3 % | 0.3 % |
| Fullscreen idle RSS (client in the PTY) | 13 MiB | 11 MiB |
| Bytes written while idle | 0 | 0 |

The `origin/main` client failed 5 of the current smoke's checks (steps added on this branch); its idle step ran and passed. Idle CPU at 0.3 % is at the resolution of a 3 s `ps` sample, so the two builds are not distinguishable there.

## Historical: the TypeScript TUI

These numbers come from the earlier TypeScript/OpenTUI client (`packages/tui`, removed). They are kept only for comparison and were measured on a different harness (`script/smoke/tui-bench.sh`, also removed): one M-series Mac, bun 1.4.2, mock provider.

| State | Startup to render | Idle CPU | RSS |
|---|---|---|---|
| From source, home screen, upstream-equivalent build | 3.5–5.4 s | 3.1–4.5 % | 830–860 MiB |
| From source, idle in a session after one reply | 4.0 s | 3.9 % | 774 MiB |
| Compiled binary, home screen | 1.4 s | 1.8–2.1 % | 390–510 MiB (about 185 TUI + 330 server) |
| Compiled binary, idle in a session after one reply | 1.4 s | 1.8 % | 443 MiB |

The RSS columns include a server process; the Rust bench above measures the client logic only. Do not read the two tables as a like-for-like comparison.

## Session history assembly

Median per `SessionHistory.load`, alternating user and assistant (tool) messages:

| Messages | Tool output | Upstream (`c0d49f1`) | This fork |
|---|---|---|---|
| 100 | 4 KB | 1.0 ms | 0.7 ms |
| 1,000 | 4 KB | 6.8 ms | 0.9 ms |
| 5,000 | 4 KB | 32.3 ms | 5.9 ms |
| 10,000 | 4 KB | — | 12.7 ms |
| 2,000 | 50 KB | 24.8 ms (RSS 725 MiB) | 1.6 ms (RSS 432 MiB) |

## Event stream parsing

| Measure | Before | After |
|---|---|---|
| Parse one 12 MiB SSE event in 4 KiB chunks | 3.4 s | 14 ms |
| Parse one 15 MiB SSE event in 1 KiB chunks | 28.6 s | 24 ms |
| SSE event over 16 MiB | Stream fails, reconnect after backoff | Event skipped, stream replaced at once |

These rows measured the deleted TypeScript client (`packages/client`). The Rust client's SSE parser is `crates/plasma-protocol/src/sse.rs`, which this table does not cover.

## First-request prefix

The prefix is everything a session sends before the user's first message: the system prompt, environment, instructions and tool definitions. It is paid on every step and decides how much provider prompt caching saves. Tokens are bytes / 4.

| Prefix, empty project | TypeScript server | Rust kernel, before token diet | Rust kernel |
|---|---|---|---|
| System prompt with environment and date | ~4.1 KB, ~1,020 tokens | 362 tokens (with session ID) | 321 tokens |
| Tool descriptions and schemas | ≥ 13.7 KB, ≥ 3,420 tokens (21 tools) | 642 tokens (7 tools + `agent`) | 630 tokens |
| Total | ≥ 4,440 tokens | 1,004 tokens | 951 tokens |

- Rust: `cargo test -p plasma-kernel --test prompt -- --nocapture` prints the numbers. The test serialises `prompt::build` plus every `plasma_tools::all()` spec, the default `web_search` (keyless Exa; `provider = "none"` removes its ~85 tokens) and the `agent` tool, and fails above 1,300 tokens (system prompt alone: 390).
- TypeScript system prompt: `SessionSystemPrompt.make(["shell", "write", "edit"])` from `packages/core/src/session/system-prompt.ts` (3,679 bytes) plus the environment, date and session blocks from `packages/core/src/instructions/builtins.ts` (~420 bytes).
- TypeScript tools: the `description:` string literals in `packages/core/src/tool/plugin/*.ts` (12,591 bytes) plus `packages/core/src/tool/patch.txt` (1,092 bytes). This is a lower bound: it leaves out JSON schema structure, descriptions defined outside those files, and the skill, agent and workflow listings the server also inlines.
- Instructions files (AGENTS.md and the global AGENTS.md) are the user's text and are excluded from both columns.

## Request tokens per turn

Every step resends the prefix and the history, so a turn costs the sum of its request bodies. `cargo test -p plasma-kernel --test kernel token_breakdown -- --nocapture` captures the Anthropic request bodies a fake provider receives and prints bytes / 4 per component, per request and summed. The four-step turn reads a file, greps, edits, runs a shell command and answers (5 requests, each step with signed thinking); the subagent turn delegates to `explore`, which greps and answers (2 parent and 2 child requests). The workspace has a two-line AGENTS.md.

| Component, summed over the turn | Four-step, before | Four-step, after | Subagent, before | Subagent, after |
|---|---|---|---|---|
| System: base prompt | 1,695 | 1,510 | 1,356 | 1,208 |
| System: env block (cwd, platform, git, date) | 180 | 160 | 144 | 128 |
| System: instruction headers, session ID, separators | 140 | 20 | 112 | 16 |
| System: AGENTS.md and agent prompt text (user's) | 75 | 75 | 94 | 94 |
| Tools: read, write, edit, glob, grep, shell, question | 2,335 | 2,305 | 1,312 | 1,288 |
| Tools: `agent` | 880 | 855 | 352 | 342 |
| History: ids, roles, wrappers | 796 | 755 | 157 | 149 |
| History: reasoning replay (thinking + signature) | 726 | 726 | 0 | 0 |
| History: grep result | 429 | 363 | 120 | 104 |
| History: other payload (prompt, text, call inputs, read/edit/shell/agent results) | 1,152 | 1,152 | 101 | 101 |
| Total | 8,408 | 7,921 | 3,748 | 3,430 |

- The Anthropic wire marks the system prompt (which the tools precede) and the last two user messages with `cache_control`, so from the second step on the whole previous request is a cache read once it passes the model's minimum cacheable length. Before, no breakpoint was set and nothing was cached.
- Bytes / 4 over-counts JSON structure: wrapper and schema bytes are wire bytes, and providers bill their own rendering of them.
