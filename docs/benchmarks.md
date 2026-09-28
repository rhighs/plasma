# Benchmarks

Simple repeatable scripts; numbers are from one M-series Mac, bun 1.4.2. Re-run them before and after a change that touches the measured path.

| Script | Measures |
|---|---|
| `packages/core/script/bench-session-history.ts [--messages N] [--steps S] [--tool-bytes B]` | per-step session history assembly (what the runner reads before every model call), heap, RSS |
| `script/smoke/tui-bench.sh [idle-seconds]` (`SESSION=1` to idle inside a session, `SUPERCODE_BIN=./bin/supercode` for the binary) | TUI startup to first render, idle CPU, RSS |
| `script/smoke/tui-smoke.sh` | end-to-end correctness: render, streamed reply, tool call, bounded write preview, Esc interrupt, prompt after Esc |
| `packages/tui/test/render-budget.test.tsx` | TUI render passes over 2 s with a session open (idle, running, running without tabs, animations off) |
| `packages/client/test/solid-window.test.ts` | client store under 5,000 streamed steps (10,000 parts): retained messages and parts, heap growth |
| `packages/client/test/promise.test.ts` (`multi-megabyte`) | SSE parsing time for a 12 MiB event in 4 KiB chunks |

## Session history assembly

Median per `SessionHistory.load`, alternating user / assistant(tool) messages:

| Messages | Tool output | Upstream (`c0d49f1`) | This fork |
|---|---|---|---|
| 100 | 4 KB | 1.0 ms | 0.7 ms |
| 1,000 | 4 KB | 6.8 ms | 0.9 ms |
| 5,000 | 4 KB | 32.3 ms | 5.9 ms |
| 10,000 | 4 KB | — | 12.7 ms |
| 2,000 | 50 KB | 24.8 ms (RSS 725 MiB) | 1.6 ms (RSS 432 MiB) |

## TUI (from source, `--standalone`, mock provider)

| State | Startup to render | Idle CPU | RSS |
|---|---|---|---|
| Home screen, upstream-equivalent build | 3.5–5.4 s | 3.1–4.5 % | 830–860 MiB |
| Idle inside a session after one reply | 4.0 s | 3.9 % | 774 MiB |

## TUI (compiled `supercode` binary, `--standalone`, mock provider)

TUI process plus its `serve --stdio` server; `SUPERCODE_BIN=./bin/supercode script/smoke/tui-bench.sh 10`.

| State | Startup to render | Idle CPU | RSS (TUI + server) |
|---|---|---|---|
| Home screen | 1.4 s | 1.8–2.1 % | 390–510 MiB (~185 + ~330) |
| Idle inside a session after one reply | 1.4 s | 1.8 % | 443 MiB |

## TUI render passes (render-budget test, 2 s window, test renderer at 60 fps)

| State | Before | After |
|---|---|---|
| Idle, session open | 0 | 0 |
| Running, tab pulse on (default) | 114 | 57 |
| Running, tabs off (prompt spinner only) | 49 | 17 |
| Running, animations off | 0 | 0 |

## Client store and event stream

| Measure | Before | After |
|---|---|---|
| Messages / parts retained after 5,000 streamed steps | 5,000 / 10,000 | 377 / 754 |
| Heap growth over the last 4,000 of those steps | +11.1 MiB | +0.0 MiB |
| Parse one 12 MiB SSE event in 4 KiB chunks | 3.4 s | 14 ms |
| Parse one 15 MiB SSE event in 1 KiB chunks | 28.6 s | 24 ms |
| SSE event over 16 MiB | stream fails, reconnect after backoff | event skipped, stream replaced at once |
