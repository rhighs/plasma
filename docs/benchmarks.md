# Benchmarks

Recorded measurements and commands for checking performance before and after changes to hot paths.

| Command | What it verifies |
| --- | --- |
| `cargo test -p plasma-tui --test idle` | Confirms the Rust TUI schedules zero idle repaints (wall-clock frame-time and RSS gates were removed because thresholds vary by host). |

## Rust TUI

**Test machine:** Apple M4, 16 GB RAM, macOS 26.5.2, rustc 1.93.1 (`rust-toolchain.toml`), release profile (2026-10-24).

**Historical benchmark harness (test removed):** A session with 10,000 rendered lines at 120 columns replayed 400 `session.text.delta` events (2 seconds at 200 deltas/s) from `crates/plasma-tui-core/testdata/events/stream.jsonl`. Each delta ran the reducer, commit planner, and a full draw into a 120x40 ratatui `TestBackend`. Frame time measured rendering-thread CPU time (`CLOCK_THREAD_CPUTIME_ID`) to isolate OS scheduling noise, with wall-clock p50/p99 printed alongside. RSS read the test process via `ps -o rss` on macOS and `/proc/self/statm` on Linux.

| Metric | Target | Measured (3 release runs) |
| --- | --- | --- |
| Frame p50 | - | 0.67-0.78 ms |
| Frame p99 | <= 16.6 ms (one 60 Hz frame) | 1.33-2.17 ms |
| RSS at 10,000 transcript lines | < 80 MiB | 20 MiB |
| Live blocks during streaming | 1 (open turn only) | 1 |
| Retained blocks | <= 204 (`MESSAGE_WINDOW` 200 + 4) | 201 |
| Idle repaints | 0 | 0 (`an_idle_connected_client_schedules_no_render` checks that idle ticks schedule no draw, active turns do, and drawing stops again on `session.idle`) |
| Cold start to first prompt (historical two-process build, 2026-10-25) | - | 724-933 ms across 3 release runs (pre-foreground architecture) |

Caveat: frame timing covers the reducer, layout/commit plan, and ratatui draw into an in-memory buffer. It excludes terminal I/O and GPU rasterization by the host terminal emulator.

### Render-path caching comparison (`rust-tui`)

Measured on the same machine on 2026-10-25. "Before" is `origin/main` (`a0efa1ade4`); "after" includes the render-path changes (`522668f12c`, `26e92d0e04`, `d70a78473b`) and per-message wrapped-block caching. Each replay row reflects 3 release runs of one isolated test (`cargo test --release -p plasma-tui --test replay_bench <name> -- --test-threads=1`). Idle figures come from a fullscreen release client running 3 seconds idle in a PTY after one reply, reading CPU from `ps`.

| Metric | Before (`origin/main`) | After (cached render path) |
| --- | --- | --- |
| Replay frame CPU p50 | 0.63-0.68 ms | 0.40-0.42 ms |
| Replay frame CPU p99 | 1.05-1.16 ms | 0.60-0.61 ms |
| Replay RSS | 19-20 MiB | 19 MiB |
| Fullscreen frame p50 / p99 (cached rows) | no baseline test on `origin/main` | 0.38-0.40 ms / 0.57-0.60 ms (RSS 17 MiB) |
| Fullscreen idle CPU (3 s window) | 0.3% | 0.3% |
| Fullscreen idle RSS (client in PTY) | 13 MiB | 11 MiB |
| Terminal bytes written while idle | 0 | 0 |

At 0.3%, idle CPU sits at the resolution floor of a 3-second `ps` sample, so the two builds are effectively tied there.

## Historical baseline: TypeScript TUI

Collected from the removed TypeScript/OpenTUI client (`packages/tui`) using the retired `script/smoke/tui-bench.sh` harness on an Apple Silicon Mac (bun 1.4.2, mock provider). Kept strictly as a historical reference; its RSS numbers include both TUI and server processes, so they are not directly comparable to the client-only Rust table above.

| Scenario | Startup to render | Idle CPU | RSS |
| --- | --- | --- | --- |
| From source, home screen (upstream-equivalent) | 3.5-5.4 s | 3.1-4.5% | 830-860 MiB |
| From source, idle after one reply | 4.0 s | 3.9% | 774 MiB |
| Compiled binary, home screen | 1.4 s | 1.8-2.1% | 390-510 MiB (~185 TUI + ~330 server) |
| Compiled binary, idle after one reply | 1.4 s | 1.8% | 443 MiB |

## Session history loading

Median `SessionHistory.load` latency across alternating user and assistant tool messages:

| Messages | Tool output size | Upstream (`c0d49f1`) | Plasma |
| --- | --- | --- | --- |
| 100 | 4 KB | 1.0 ms | 0.7 ms |
| 1,000 | 4 KB | 6.8 ms | 0.9 ms |
| 5,000 | 4 KB | 32.3 ms | 5.9 ms |
| 10,000 | 4 KB | - | 12.7 ms |
| 2,000 | 50 KB | 24.8 ms (RSS 725 MiB) | 1.6 ms (RSS 432 MiB) |

## SSE parsing (retired TypeScript client)

Recorded on the deleted `packages/client` SSE transport; the current foreground binary calls the kernel in-process without SSE.

| Case | Before | After |
| --- | --- | --- |
| Single 12 MiB SSE event in 4 KiB chunks | 3.4 s | 14 ms |
| Single 15 MiB SSE event in 1 KiB chunks | 28.6 s | 24 ms |
| SSE event larger than 16 MiB | Stream failed and backed off | Event skipped and stream replaced immediately |

## First-request prompt prefix

The prefix covers everything sent ahead of the first user turn: system prompt, environment block, and built-in tool schemas. Every step resends it, so keeping it small lowers both latency and token bills. Estimates use `bytes / 4`.

| Prefix in an empty project | Earlier TypeScript server | Rust kernel (initial) | Rust kernel (current) |
| --- | --- | --- | --- |
| System prompt, environment, and date | ~4.1 KB (~1,020 tokens) | 362 tokens (with session ID) | 321 tokens |
| Tool descriptions and JSON schemas | >= 13.7 KB (>= 3,420 tokens, 21 tools) | 642 tokens (7 tools + `agent`) | 630 tokens |
| Total | >= 4,440 tokens | 1,004 tokens | 951 tokens |

- Run `cargo test -p plasma-kernel --test prompt -- --nocapture` to print current numbers. The test serializes `prompt::build`, all `plasma_tools::all()` specs, default keyless Exa `web_search` (`provider = "none"` trims ~85 tokens), and `agent`, failing above 1,300 total tokens (390 for the system prompt alone).
- User `AGENTS.md` files are excluded from all columns.
- The TypeScript tool column is a lower bound measured from `description:` literals in `packages/core/src/tool/plugin/*.ts` (12,591 bytes) plus `packages/core/src/tool/patch.txt` (1,092 bytes), excluding JSON schema structure and injected skill/agent listings.

## Total request tokens per turn

Because each step resends prefix plus conversation history, turn cost is the sum across all step requests. Run `cargo test -p plasma-kernel --test kernel token_breakdown -- --nocapture` to capture fake Anthropic requests and print `bytes / 4` per section.

The four-step scenario reads a file, greps, edits, runs a shell command, and answers (5 requests with signed thinking). The subagent scenario delegates grep work to a child agent (2 parent + 2 child requests). Both use a workspace with a two-line `AGENTS.md`.

| Component (summed across turn) | Four-step before | Four-step after | Subagent before | Subagent after |
| --- | --- | --- | --- | --- |
| System: base prompt | 1,695 | 1,510 | 1,356 | 1,208 |
| System: environment block (cwd, OS, git, date) | 180 | 160 | 144 | 128 |
| System: instruction headers, session ID, separators | 140 | 20 | 112 | 16 |
| System: user `AGENTS.md` and agent prompt text | 75 | 75 | 94 | 94 |
| Tools: read, write, edit, glob, grep, shell, question | 2,335 | 2,305 | 1,312 | 1,288 |
| Tools: `agent` | 880 | 855 | 352 | 342 |
| History: IDs, roles, wrappers | 796 | 755 | 157 | 149 |
| History: reasoning replay (thinking + signature) | 726 | 726 | 0 | 0 |
| History: grep result | 429 | 363 | 120 | 104 |
| History: remaining payloads (prompts, text, inputs, results) | 1,152 | 1,152 | 101 | 101 |
| **Total** | **8,408** | **7,921** | **3,748** | **3,430** |

On the Anthropic wire, Plasma places `cache_control` breakpoints on the tools, system prompt, and last two user messages, turning prior context into cache reads once it meets the provider's minimum cacheable length. Note that `bytes / 4` slightly overestimates raw token counts because providers tokenize JSON wrapper syntax more compactly than plain prose.
