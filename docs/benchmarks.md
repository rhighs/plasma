# Benchmarks

Simple repeatable scripts; numbers are from one M-series Mac, bun 1.4.2. Re-run them before and after a change that touches the measured path.

| Script | Measures |
|---|---|
| `packages/core/script/bench-session-history.ts [--messages N] [--steps S] [--tool-bytes B]` | per-step session history assembly (what the runner reads before every model call), heap, RSS |
| `script/smoke/tui-bench.sh [idle-seconds]` (`SESSION=1` to idle inside a session, `OCL_BIN=./bin/ocl` for the binary) | TUI startup to first render, idle CPU, RSS |
| `script/smoke/tui-smoke.sh` | end-to-end correctness: render, streamed reply, tool call, Esc interrupt, prompt after Esc |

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
