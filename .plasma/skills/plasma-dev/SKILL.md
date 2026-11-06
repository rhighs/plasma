---
name: plasma-dev
description: Use when interactively running, debugging, or verifying plasma's own CLI, Rust TUI or server during development in this repo — building and launching the Rust client from source, driving it in a real PTY, running the PTY smoke, hitting the server/API directly, reading log files, or attaching Bun's inspector to the CLI or server.
---

# Debugging plasma itself

Workflow for interactively exercising the CLI, the Rust TUI and the server while developing in this repo. Bun commands run from `packages/cli` unless noted otherwise; `cargo` commands run from the repository root.

## Server/client model

plasma is a client/server system, not a single monolithic process:

- **Server process** runs the Effect HTTP API (`packages/server`) and owns all domain state: sessions, database, plugins, permissions, Location services. It's started by the `serve` command (`packages/cli/src/commands/handlers/serve.ts`).
- **TUI process** is the Rust binary `plasma-tui`, a separate process that runs no application logic itself. It is an HTTP/SSE client of the server through the hand-written `crates/plasma-protocol`; its state lives in the `AppState` reducer in `crates/plasma-tui-core`. The CLI spawns it through `packages/cli/src/tui-process.ts` and passes the endpoint and credentials in a one-line JSON handshake on stdin, never in argv.
- **Discovery**: CLI processes find the shared server through a JSON registration file at `~/.local/state/plasma/service-stable.json` for the installed binary (or `service-local.json` for source runs) containing `{id, version, url, pid}`. A separate password file under `~/.config/plasma/service-<channel>.json` provides HTTP Basic auth. Before reusing a registration, the client calls `GET /health` to confirm the server is alive, authenticated, and version-compatible.
- **Sharing**: because of this registration/health-check dance, many concurrent `plasma`/TUI invocations converge on one shared background daemon rather than each spawning their own. If no compatible healthy daemon is found, a new one is spawned detached (`serve --service`) and registers itself.
- **`bun dev service start|status|stop|restart`** manages this shared background daemon's lifecycle directly — useful when you need to force a fresh server, confirm one is running, or kill a stuck one.
- **Standalone mode** (`--standalone`) opts a single invocation out of the shared daemon: it spawns a private one-off `serve --stdio --port 0` child tied to that invocation's lifetime, with its own random password. Use this to isolate a debugging session from your other running plasma sessions.
- Every log line is tagged `role=server` or `role=cli` and a per-process `run=<id>`, so you can distinguish server-side and client-side activity in one shared log file (see "Logs" below) even when both roles are interleaved from concurrent processes.

## Building and starting the Rust TUI from source

- Build the client from the repository root: `cargo build -p plasma-tui` (debug) or `cargo build --release -p plasma-tui`. The toolchain is pinned in `rust-toolchain.toml`.
- Point the CLI at the build. Either set `PLASMA_TUI_BIN` to the binary, or set `PLASMA_TUI_DEV=1` to use `target/release/plasma-tui`, then `target/debug/plasma-tui`:

```bash
cargo build -p plasma-tui
PLASMA_TUI_BIN="$PWD/target/debug/plasma-tui" bun run dev            # from the repository root
PLASMA_TUI_DEV=1 bun dev --standalone                                   # from packages/cli, private server
```

- The CLI runs `plasma-tui --version` before every launch and refuses a binary whose version differs from `TUI_CLIENT_VERSION` in `packages/cli/src/tui-process.ts`. Rebuild both from the same revision.
- A Rust change needs a rebuild and a relaunch; there is no hot reload.
- `plasma-tui` cannot run without the CLI: it expects the handshake on stdin.

## PTY smoke (no credentials)

- `script/smoke/tui-rust-smoke.sh` runs the release gate in a real PTY against the mock OpenAI-compatible provider (`script/smoke/mock-openai.ts`), with isolated XDG directories. It covers launch, a streamed reply, a permission approval, an interrupt, quit and terminal restore. It also checks that the password never appears in argv or logs, and prints cold start to interactive. It uses `target/debug/plasma-tui` unless `PLASMA_TUI_BIN` is set. `KEEP=1` keeps the temporary tree.
- `script/screenshots/take.sh` uses the same harness to regenerate `docs/screenshots/`.
- The harness is `script/tui-pty.ts` (Bun API: `startPty`, `waitFor`, `write`, `output`) over `script/pty-bridge.py` (a real pty with a fixed window size). Use it for new end-to-end checks; extend `mock-openai.ts` when a new user-visible behaviour needs a scripted reply.

## Interactive checks

- Run the client in a real terminal or in tmux, never as a blocking foreground process of an agent tool. For a scripted check, drive `script/tui-pty.ts` from a short Bun script and wait for visible text instead of sleeping.
- Use `--standalone` to keep a check away from your other running sessions.
- Check the restore after quit: the cursor is visible, bracketed paste is off, and the shell prompt is usable.
- For resize-sensitive changes, resize the terminal, then press `ctrl+l` to write the history again at the new width.
- Narrow widths and tiers: test at 60 columns and below, and with `PLASMA_GLYPHS=ascii`, `PLASMA_COLOR=16` and `NO_COLOR=1`.

## Server/API debugging

- Use `bun dev api --help` from `packages/cli` to inspect the API debugging command. It sends one request to the V2 server using the same daemon discovery/auth path as the CLI.
- Use `bun dev api` to introspect the server-side data backing the TUI. This is useful when debugging UI bugs: compare what the screen renders with the raw session, message, event, agent, or health data returned by the API to determine whether the bug is in the server state, the protocol decoding (`crates/plasma-protocol`), the reducer (`crates/plasma-tui-core`), or the rendering (`crates/plasma-tui`).
- `bun dev api` accepts either an OpenAPI operation ID or a raw HTTP method plus path:

```bash
bun dev api get /health
bun dev api get /openapi.json
bun dev api <operationId> --param key=value
```

- Pass JSON request bodies with `--data`/`-d`; the command sets `content-type: application/json` automatically unless you provide a header. Add extra headers with `--header`/`-H name:value`.
- If no compatible background server is registered, `bun dev api` starts one through the daemon service. Use `bun dev service status`, `bun dev service restart`, and `bun dev service stop` when you need explicit lifecycle control.
- Prefer raw method/path calls for quick server debugging and operation IDs when exercising documented OpenAPI routes with path or query parameters.

## Auditing installed `plasma` sessions

The installed binary uses `~/.local/share/plasma/plasma-stable.db` and source runs use `plasma-local.db`, with logs under `~/.local/share/plasma/log/`; `PLASMA_DB` can override the database. Before calling `plasma api`, inspect `~/.local/state/plasma/service-stable.json` because the command may start a daemon when none is healthy.

For a supplied `ses_...` ID, compare three sources:

- `plasma api get /api/session/active` and the Session/message endpoints for live server state.
- The database's ordered `event` rows for durable history.
- `crates/plasma-tui-core/src/update.rs` (the reducer) and `crates/plasma-tui/src/transcript.rs` (rendering and commit policy) for the client projection.

Locate an uncertain database without modifying it:

```bash
SESSION=ses_...
for db in ~/.local/share/plasma/*.db; do
  sqlite3 "file:$db?mode=ro" "select 1 from session where id='$SESSION' limit 1" 2>/dev/null | grep -q 1 && printf '%s\n' "$db"
done
```

## Logs

- Log files live under `~/.local/share/plasma/log/`. Source runs write `plasma-local.log`; the installed binary writes `plasma.log`. Both are append-only, shared across every CLI and server process on the machine.
- Each line is structured `key=value` text: `timestamp`, `level`, `run=<id>` (per-process run ID), `message`, and a `role=cli` or `role=server` tag. Use `run=` to isolate one process's activity and `role=` to separate client-side from server-side log lines, since a shared daemon interleaves many processes' output in one file.
- Tail the live file while reproducing an issue instead of guessing from stale output:

```bash
tail -f ~/.local/share/plasma/log/plasma-local.log
```

- Filter to one run or role when the file is noisy:

```bash
grep 'run=8fc3b1d5' ~/.local/share/plasma/log/plasma-local.log
grep 'role=server' ~/.local/share/plasma/log/plasma-local.log
```

- `PLASMA_LOG_LEVEL` controls verbosity (default `INFO`); set it before starting `bun dev` or `serve` to get `DEBUG` output for a specific repro.
- `PLASMA_PRINT_LOGS=1` additionally tees log output to stderr of the process that emitted it, which is useful when a process fails before you'd think to check the shared log file.
- The Rust client writes its own owner-only, redacted log to `~/.local/share/plasma/log/tui.log` (`$XDG_DATA_HOME/plasma/log/tui.log`), rotated once at 2 MiB to `tui.log.1`. Transcript bodies are logged only with `PLASMA_LOG_TRANSCRIPT=1`. After a panic the client restores the terminal and prints `plasma-tui crashed. Diagnostics: <path>`.

## Heap snapshots

The CLI installs a `SIGUSR1` listener on non-Windows processes in `packages/cli/src/heap.ts`. Use it to capture the installed `plasma` server without restarting it or attaching an inspector.

1. Find the processes and inspect their roles and memory:

```bash
pgrep -a -f 'plasma'
ps -o pid,ppid,rss,vsz,lstart,etime,cmd -p <pid>,<pid>
```

2. Signal the process whose heap needs investigation. For shared-service memory, target the `plasma serve --service` child, not the short wrapper or the `plasma-tui` process (a Rust binary, which has no JavaScript heap):

```bash
kill -USR1 <server-pid>
```

3. Wait for `heap snapshot written` in the channel's log before opening the file. Snapshots are written to the same log directory as `heap-<pid>-<timestamp>.heapsnapshot`; writing a large heap can take several seconds and the file is incomplete until the completion message appears:

```bash
grep 'heap snapshot' ~/.local/share/plasma/log/plasma.log | tail
find ~/.local/share/plasma/log -maxdepth 1 -name 'heap-<server-pid>-*.heapsnapshot' -printf '%T@ %s %p\n' | sort -nr | head
```

Use `plasma-local.log` instead for a source run. The log's `path=` field is authoritative.

4. Analyze the snapshot with Chrome DevTools, a V8 heap snapshot parser, or a temporary tool installed outside the repository. Start with the largest retained objects, dominators, object counts grouped by constructor/name, and retainer paths back to GC roots. Relate suspicious names and paths back to the source tree rather than treating large shallow allocations as leaks.

For command-line analysis, install tooling under `/tmp/plasma`, not in the repository. For example, MemLab can rank dominators and trace a reported heap object ID back to a GC root:

```bash
npm install --prefix /tmp/plasma/heap-analysis @memlab/cli
/tmp/plasma/heap-analysis/node_modules/.bin/memlab analyze object-size --snapshot <snapshot>
/tmp/plasma/heap-analysis/node_modules/.bin/memlab analyze shape --snapshot <snapshot>
/tmp/plasma/heap-analysis/node_modules/.bin/memlab trace --snapshot <snapshot> --node-id=<id>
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
plasma api get /api/health
```

Use `bun dev api get /api/health` instead when targeting the local/dev channel.

2. Start the capture:

```bash
kill -PROF <server-pid>
```

3. Wait for `CPU profile written` in the channel's log before opening the file. Profiles are written to the same log directory as `cpu-<pid>-<timestamp>.cpuprofile`; the log's `path=` field is authoritative:

```bash
grep 'CPU profile' ~/.local/share/plasma/log/plasma.log | tail
find ~/.local/share/plasma/log -maxdepth 1 -name 'cpu-<server-pid>-*.cpuprofile' -printf '%T@ %s %p\n' | sort -nr | head
```

Use `plasma-local.log` for a source run. Load the completed `.cpuprofile` in Chrome DevTools or another V8 CPU profile viewer and inspect the hottest functions, call stacks, and self time during the controlled workload.

## Debugger

- To debug the CLI or a standalone server with Bun's inspector, launch the CLI entrypoint with an inspector URL, then attach a debugger to that URL:

```bash
bun run --inspect=ws://localhost:6499/ src/index.ts --standalone
```

- Use `--inspect-wait` or `--inspect-brk` when execution must pause until a debugger attaches.
- The Rust client is a separate native process. Debug it with `lldb` or `rust-gdb` attached to the `plasma-tui` PID, or reproduce the issue in a reducer test in `crates/plasma-tui-core/tests` first: the reducer is pure, so most state bugs reproduce without a terminal.

## Verification

- Run `bun typecheck` from `packages/cli` after CLI changes, and `bun test` from the package directory. Do not run tests from the repository root.
- After Rust changes, run from the repository root: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- After a protocol change, run `bun run --cwd packages/protocol generate`, then `cargo test -p plasma-protocol --test contract`.
- For user-visible changes, run `script/smoke/tui-rust-smoke.sh` and check the initial render, the changed interaction, `ctrl+c` behaviour and terminal restore.
