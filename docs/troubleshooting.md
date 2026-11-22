# FAQ and troubleshooting

**`plasma-tui not found`.**
`plasma` launches the client next to its own executable. Build both (`cargo build -p plasma-cli -p plasma-tui`), run `./install.sh`, or set `PLASMA_TUI_BIN`. A copy of `plasma` made elsewhere does not look further; when `install.sh` already put a `plasma-tui` in `~/.local/share/plasma/bin`, the error names it, so run the `plasma` beside it or set `PLASMA_TUI_BIN` to it.

**A prompt fails with "no model selected" or "unknown provider".**
The client opens the `/models` picker with your prompt kept, and sends it after you pick; the pick is remembered in `state.toml` for new sessions. With no connected provider it says so: `/connect chatgpt`, or `/connect <cell> <key>`. To set a default for every client, put `model = "<cell>/<model>"` in `~/.plasma/config.toml` (or a project's `.plasma/config.toml`) or set `PLASMA_MODEL`, and make sure the cell exists and has a credential. `plasma doctor` lists every cell and whether it has one.

**`TERM=dumb cannot run the interactive client`.**
The TUI needs cursor addressing. Run it from a real terminal, or set `TERM=xterm-256color`.

**Esc doesn't stop the agent.**
`esc` dismisses an open popup or overlay first. Press it again to interrupt the running turn. `ctrl+c` clears the prompt without interrupting.

**Shift+Enter sends the prompt instead of adding a line.**
Your terminal sends a bare Enter. Use `ctrl+j` or `alt+enter`, or in tmux 3.2+ run `set -s extended-keys on`.

**A copy is reported as unconfirmed.**
The TUI copies with OSC 52, which terminals never acknowledge, and says so on the status line after each copy. Under tmux it loads a tmux buffer instead and reports the copy confirmed when the outer terminal has tmux's `clipboard` feature; add it with `set -as terminal-features '<TERM>:clipboard'`.

**A second `plasma serve` fails with a lock error.**
One kernel owns a data directory at a time, and plain `plasma` already keeps one running in the background. Use it (plain `plasma` attaches), `plasma stop` it first, or point the second at other data with `XDG_DATA_HOME`.

**`plasma` says the server did not start.**
The background server writes to `~/.local/share/plasma/log/server.log`; the error names it.

**A config, MCP or key change has no effect.**
The background server reads them at start. `plasma stop`, then `plasma`. This also ends running turns; `plasma doctor` shows how many are running.

**The server outlives `/exit`.**
By design. `plasma stop` ends it; `plasma stop --force` kills one that does not answer.

**A workflow stopped after a restart.**
Runs that were running when the process stopped open paused. Open the run from `ctrl+w` and press `p` to resume; finished `agent()` calls replay from the journal.

**`plasma bfm status` says BFM is not running, but BFM tools work.**
Plasma has no native `bfm` command; BFM runs as an external MCP server configured in `config.toml` (`[mcp.bfm]`). Use the BFM CLI directly and `plasma mcp test bfm` to check Plasma's MCP connection to it; Plasma does not start, reconfigure or migrate the backend automatically.

**Where are the logs?**
The TUI writes `~/.local/share/plasma/log/tui.log`; transcript bodies are left out unless `PLASMA_LOG_TRANSCRIPT=1`.

**macOS asks plasma to access data from other apps.**
Two causes, both fixed. First, directory walks (glob, grep, `@` completion, stem file watches) that start at your home directory or above no longer enter `~/Library`, where other apps keep their data; a walk started inside `~/Library` still runs because you asked for it. Second, a build signed ad hoc looks like a new app after every reinstall, so an earlier Allow is forgotten. `install.sh` now signs `plasma` and `plasma-tui` on macOS with `PLASMA_CODESIGN_IDENTITY` if set, else the first identity from `security find-identity -v -p codesigning`, else ad hoc. For a stable identity, run `script/codesign-setup` once: it creates a self-signed "Plasma Local Signing" certificate in the login keychain and asks for your password once to trust it for code signing. Then reinstall and click Allow one last time.

## Server diagnostics

Server diagnostics are off by default. Start a new server with `PLASMA_LOG=info plasma` for lifecycle, retry and provider failure records, or `PLASMA_LOG=debug plasma` for request operations, step and tool timing, provider response status and token counts. Run `plasma stop` first if a server is already running. Foreground `plasma serve` writes diagnostics to stderr; a detached server appends them to `$XDG_DATA_HOME/plasma/log/server.log` (otherwise `~/.local/share/plasma/log/server.log`). The file is mode 0600 and rotates to `server.log.1` at the next detached start after exceeding 5 MiB, not during a run. Service output follows its service manager instead; set `PLASMA_LOG` in the service environment and restart it.

Diagnostic records are JSON lines with `time_ms` (Unix milliseconds), `level`, `component` and `data`. They exclude prompts, responses, tool arguments and output, credentials, URLs, request paths and free-form errors; provider failures report a category or HTTP status instead. The file can also contain ordinary server startup output and errors, which are not these structured records. The TUI log and its separate transcript opt-in are unchanged.

### OpenTelemetry

Set any of these variables in the server's environment before it starts to export that signal as OTLP/HTTP JSON. Each is opt-in and independent of `PLASMA_LOG`.

| Variable | Example |
| --- | --- |
| `PLASMA_OTLP_LOGS_ENDPOINT` | `http://127.0.0.1:4318/v1/logs` |
| `PLASMA_OTLP_TRACES_ENDPOINT` | `http://127.0.0.1:4318/v1/traces` |
| `PLASMA_OTLP_METRICS_ENDPOINT` | `http://127.0.0.1:4318/v1/metrics` |

Only numeric loopback HTTP addresses and the exact path for each signal are accepted. The exporter uses no proxy, redirects, credentials or custom headers. Export uses a separate field allowlist: no prompts, outputs, session IDs, paths, provider URLs or secrets. Logs may include generated turn IDs; traces use random span and trace IDs, and metric points have no event IDs or labels.

Traces cover timed turns, logical model steps, individual turn provider attempts, and tool runs. Steps include retry waits. Attempts, tools, and steps are children of the turn. Server requests are separate spans. Provider calls outside the turn loop report transport metrics, but not spans. Response-head and stream-end timings both start at the provider request; stream-end alone doesn't indicate success. Paths without a timed finish don't produce a span. No tracing headers are read or propagated.

Metrics use delta duration histograms in seconds and counters for errors, retries, reported tokens, tool calls and server lifecycle. Retry wait records the scheduled delay, not time actually slept. Token counts are observed values from the final step attempt, not total provider usage across retries.

The signals share a background queue of 128 records, processed in batches of up to 32. A full queue drops new records, and trace correlation is limited to 128 active turns. Failed exports aren't retried; graceful shutdown allows up to 500 ms for a best-effort flush.
