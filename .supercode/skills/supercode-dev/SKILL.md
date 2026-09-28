---
name: supercode-dev
description: Use when interactively running, debugging, or verifying supercode's own V2 CLI/TUI or server during development in this repo — starting the dev TUI, driving it with termctrl, comparing V2 against the legacy TUI, hitting the V2 server/API directly, reading log files, or attaching Bun's inspector.
---

# Debugging supercode itself

Workflow for interactively exercising the V2 CLI/TUI and server while developing in this repo. All commands below run from `packages/cli` unless noted otherwise.

## Server/client model

supercode is a client/server system, not a single monolithic process:

- **Server process** runs the Effect HTTP API (`packages/server`) and owns all domain state: sessions, database, plugins, permissions, Location services. It's started by the `serve` command (`packages/cli/src/commands/handlers/serve.ts`).
- **TUI process** is a separate process that runs no application logic itself — it's an HTTP/SSE client of the server via the generated client in `packages/client`.
- **Discovery**: CLI processes find the shared server through a JSON registration file at `~/.local/state/supercode/service-stable.json` for the installed binary (or `service-local.json` for source runs) containing `{id, version, url, pid}`. A separate password file under `~/.config/supercode/service-<channel>.json` provides HTTP Basic auth. Before reusing a registration, the client calls `GET /health` to confirm the server is alive, authenticated, and version-compatible.
- **Sharing**: because of this registration/health-check dance, many concurrent `supercode`/TUI invocations converge on one shared background daemon rather than each spawning their own. If no compatible healthy daemon is found, a new one is spawned detached (`serve --service`) and registers itself.
- **`bun dev service start|status|stop|restart`** manages this shared background daemon's lifecycle directly — useful when you need to force a fresh server, confirm one is running, or kill a stuck one.
- **Standalone mode** (`--standalone`) opts a single invocation out of the shared daemon: it spawns a private one-off `serve --stdio --port 0` child tied to that invocation's lifetime, with its own random password. Use this to isolate a debugging session from your other running supercode sessions.
- Every log line is tagged `role=server` or `role=cli` and a per-process `run=<id>`, so you can distinguish server-side and client-side activity in one shared log file (see "Logs" below) even when both roles are interleaved from concurrent processes.

## Starting the dev TUI

- This package is the V2 CLI adapter. Run its `dev` script when testing the TUI; the repository-root `bun run dev` runs the same CLI from source.
- Run commands from `packages/cli`. Use `bun dev` for most debugging so the TUI starts with a private V2 server.

## Smoke test (no credentials)

- `script/smoke/tui-smoke.sh` drives the real TUI in tmux against a local mock OpenAI-compatible provider with isolated XDG directories: render, streamed reply, shell tool call, single-Esc interrupt, prompt after Esc. `SUPERCODE_BIN=./bin/supercode` runs it against the built binary.
- `script/smoke/tui-bench.sh` reports startup time, idle CPU and RSS (`SESSION=1` idles inside a session).
- Extend `script/smoke/mock-openai.ts` when a new user-visible behavior needs an end-to-end check.

## Interactive debugging with termctrl

- Use `termctrl` for interactive checks instead of starting the TUI as a blocking foreground process. It provides a real PTY, handles OpenTUI's host handshake, and can save reviewable screenshots.
- Use a dedicated session name and do not reuse or kill an unrelated session.

```bash
termctrl start supercode-v2-dev --host opentui --cols 112 --rows 34 -- bun dev
termctrl wait supercode-v2-dev "Ask anything" --timeout 20000
termctrl show supercode-v2-dev
```

- Wait for visible text before interacting instead of relying on fixed sleeps. Use the text expected from the screen under test, such as `Ask anything` or `Connect a provider`.
- Drive the running TUI with `termctrl send`. Prefix typed input with `text:` and send control keys separately so the interaction matches real terminal input.

```bash
termctrl send supercode-v2-dev 'text:example prompt' enter
termctrl send supercode-v2-dev ctrl-c
```

- Use `termctrl show` after each meaningful interaction and inspect the full visible screen for rendering errors, stale state, error toasts, and unexpected exits.
- Save PNG evidence for every user-visible bug and fix. Do not save text captures; inspect the rendered PNG. Write temporary captures outside the repository unless the artifact is intended to be committed.

```bash
termctrl save supercode-v2-dev --format png --out /tmp/supercode/v2-tui.png
```

- For resize-sensitive changes, resize the viewport, wait for the expected content, and capture the screen again:

```bash
termctrl resize supercode-v2-dev --cols 100 --rows 30
termctrl show supercode-v2-dev
```

- Source changes may require restarting the process. Use `termctrl restart supercode-v2-dev` rather than assuming the running TUI reloaded the change.
- To exercise background-service behavior, use `bun dev service start`, `bun dev service status`, and `bun dev service stop`.
- Always clean up the Terminal Control session when the check is complete:

```bash
termctrl stop supercode-v2-dev
```

## Comparing V2 against the legacy TUI

Run both versions in separate Terminal Control sessions and save PNG-only captures at equivalent states:

```bash
# From packages/cli: local V2 TUI
termctrl start supercode-v2-dev --host opentui --cols 112 --rows 34 -- bun dev

# Released legacy TUI behavior reference
termctrl start opencode-legacy --host opentui --cols 112 --rows 34 -- bunx opencode-ai@latest

termctrl save supercode-v2-dev --format png --out /tmp/supercode/v2.png
termctrl save opencode-legacy --format png --out /tmp/supercode/legacy.png
```

- Use the same viewport and send equivalent inputs to both sessions before comparing screenshots. The released CLI is a behavioral reference, not a source of V2 API design; keep the local implementation on V2 endpoints.
- Stop both sessions after comparison: `termctrl stop supercode-v2-dev` and `termctrl stop opencode-legacy`.

## Server/API debugging

- Use `bun dev api --help` from `packages/cli` to inspect the API debugging command. It sends one request to the V2 server using the same daemon discovery/auth path as the CLI.
- Use `bun dev api` to introspect the server-side data backing the TUI. This is useful when debugging UI bugs: compare what the screen renders with the raw session, message, event, agent, or health data returned by the API to determine whether the bug is in the server state, the client data layer, or the TUI rendering.
- `bun dev api` accepts either an OpenAPI operation ID or a raw HTTP method plus path:

```bash
bun dev api get /health
bun dev api get /openapi.json
bun dev api <operationId> --param key=value
```

- Pass JSON request bodies with `--data`/`-d`; the command sets `content-type: application/json` automatically unless you provide a header. Add extra headers with `--header`/`-H name:value`.
- If no compatible background server is registered, `bun dev api` starts one through the daemon service. Use `bun dev service status`, `bun dev service restart`, and `bun dev service stop` when you need explicit lifecycle control.
- Prefer raw method/path calls for quick server debugging and operation IDs when exercising documented OpenAPI routes with path or query parameters.

## Auditing installed `supercode` sessions

The installed binary uses `~/.local/share/supercode/supercode-stable.db` and source runs use `supercode-local.db`, with logs under `~/.local/share/supercode/log/`; `SUPERCODE_DB` can override the database. Before calling `supercode api`, inspect `~/.local/state/supercode/service-stable.json` because the command may start a daemon when none is healthy.

For a supplied `ses_...` ID, compare three sources:

- `supercode api get /api/session/active` and the Session/message endpoints for live server state.
- The database's ordered `event` rows for durable history.
- `packages/tui/src/context/data.tsx` and the relevant route for client projection and rendering.

Locate an uncertain database without modifying it:

```bash
SESSION=ses_...
for db in ~/.local/share/supercode/*.db; do
  sqlite3 "file:$db?mode=ro" "select 1 from session where id='$SESSION' limit 1" 2>/dev/null | grep -q 1 && printf '%s\n' "$db"
done
```

## Logs

- Log files live under `~/.local/share/supercode/log/`. Source runs write `supercode-local.log`; the installed binary writes `supercode.log`. Both are append-only, shared across every CLI and server process on the machine.
- Each line is structured `key=value` text: `timestamp`, `level`, `run=<id>` (per-process run ID), `message`, and a `role=cli` or `role=server` tag. Use `run=` to isolate one process's activity and `role=` to separate client-side from server-side log lines, since a shared daemon interleaves many processes' output in one file.
- Tail the live file while reproducing an issue instead of guessing from stale output:

```bash
tail -f ~/.local/share/supercode/log/supercode-local.log
```

- Filter to one run or role when the file is noisy:

```bash
grep 'run=8fc3b1d5' ~/.local/share/supercode/log/supercode-local.log
grep 'role=server' ~/.local/share/supercode/log/supercode-local.log
```

- `SUPERCODE_LOG_LEVEL` controls verbosity (default `INFO`); set it before starting `bun dev` or `serve` to get `DEBUG` output for a specific repro.
- `SUPERCODE_PRINT_LOGS=1` additionally tees log output to stderr of the process that emitted it, which is useful when a process fails before you'd think to check the shared log file.
- `termctrl logs <session>` surfaces stdout/stderr for a Terminal Control session specifically (e.g. inspector output or startup failures before the TUI renderer starts) — use the log file above for anything emitted by a separate server/daemon process instead.

## Heap snapshots

The CLI installs a `SIGUSR1` listener on non-Windows processes in `packages/cli/src/heap.ts`. Use it to capture the installed `supercode` server without restarting it or attaching an inspector.

1. Find the processes and inspect their roles and memory:

```bash
pgrep -a -f 'supercode'
ps -o pid,ppid,rss,vsz,lstart,etime,cmd -p <pid>,<pid>
```

2. Signal the process whose heap needs investigation. For shared-service memory, target the `supercode serve --service` child, not the short wrapper/TUI process:

```bash
kill -USR1 <server-pid>
```

3. Wait for `heap snapshot written` in the channel's log before opening the file. Snapshots are written to the same log directory as `heap-<pid>-<timestamp>.heapsnapshot`; writing a large heap can take several seconds and the file is incomplete until the completion message appears:

```bash
grep 'heap snapshot' ~/.local/share/supercode/log/supercode.log | tail
find ~/.local/share/supercode/log -maxdepth 1 -name 'heap-<server-pid>-*.heapsnapshot' -printf '%T@ %s %p\n' | sort -nr | head
```

Use `supercode-local.log` instead for a source run. The log's `path=` field is authoritative.

4. Analyze the snapshot with Chrome DevTools, a V8 heap snapshot parser, or a temporary tool installed outside the repository. Start with the largest retained objects, dominators, object counts grouped by constructor/name, and retainer paths back to GC roots. Relate suspicious names and paths back to the source tree rather than treating large shallow allocations as leaks.

For command-line analysis, install tooling under `/tmp/supercode`, not in the repository. For example, MemLab can rank dominators and trace a reported heap object ID back to a GC root:

```bash
npm install --prefix /tmp/supercode/heap-analysis @memlab/cli
/tmp/supercode/heap-analysis/node_modules/.bin/memlab analyze object-size --snapshot <snapshot>
/tmp/supercode/heap-analysis/node_modules/.bin/memlab analyze shape --snapshot <snapshot>
/tmp/supercode/heap-analysis/node_modules/.bin/memlab trace --snapshot <snapshot> --node-id=<id>
```

A single snapshot explains what retains memory at one point in time, but does not by itself prove a leak. For leak confirmation, capture a baseline, perform a controlled repeated workload, allow idle cleanup/GC when possible, capture another snapshot, and compare growth and retainer paths. Also compare snapshot heap size with process RSS: a large difference can indicate native allocations, database mappings, allocator fragmentation, or other memory outside the JavaScript heap.

```bash
cat /proc/<pid>/smaps_rollup
pmap -x <pid> | sort -k3 -nr | head -25
```

Heap serialization itself can temporarily increase RSS and allocator high-water marks, so record `ps`/`smaps_rollup` both before and after capture. Large anonymous mappings with a comparatively small live heap require native-allocation or allocator investigation; they cannot be explained from JavaScript retainer paths alone.

## CPU profiles

The CLI installs a `SIGPROF` listener on non-Windows processes in `packages/cli/src/cpu-profile.ts`. One signal starts a ten-second CPU profile and stops it automatically; additional signals are ignored while a profile is active. There is no CPU profile CLI flag or environment variable.

1. Get the PID from the health endpoint. For shared-service performance, target the server PID returned here rather than the short wrapper or TUI process:

```bash
supercode api get /api/health
```

Use `bun dev api get /api/health` instead when targeting the local/dev channel.

2. Start the capture:

```bash
kill -PROF <server-pid>
```

3. Wait for `CPU profile written` in the channel's log before opening the file. Profiles are written to the same log directory as `cpu-<pid>-<timestamp>.cpuprofile`; the log's `path=` field is authoritative:

```bash
grep 'CPU profile' ~/.local/share/supercode/log/supercode.log | tail
find ~/.local/share/supercode/log -maxdepth 1 -name 'cpu-<server-pid>-*.cpuprofile' -printf '%T@ %s %p\n' | sort -nr | head
```

Use `supercode-local.log` for a source run. Load the completed `.cpuprofile` in Chrome DevTools or another V8 CPU profile viewer and inspect the hottest functions, call stacks, and self time during the controlled workload.

## Debugger

- To debug the V2 CLI or TUI with Bun's inspector, launch the CLI entrypoint through Terminal Control with an inspector URL, then attach a debugger to that URL:

```bash
termctrl start supercode-v2-debug --host opentui --cols 112 --rows 34 -- \
  bun run --inspect=ws://localhost:6499/ src/index.ts
```

- Use `--inspect-wait` or `--inspect-brk` when execution must pause until a debugger attaches.
- Use `termctrl logs supercode-v2-debug` for inspector output or startup failures emitted before the TUI renderer starts. Use `termctrl show` for the visible full-screen TUI.

## Verification

- Run `bun typecheck` from `packages/cli` after CLI adapter changes.
- Run `bun typecheck` and `bun test` from `packages/tui` after shared TUI changes. Do not run tests from the repository root.
- Treat automated checks and Terminal Control smoke tests as complementary. For user-visible changes, verify initial render, the changed interaction, Ctrl-C exit behavior, and save a screenshot of the corrected state.
