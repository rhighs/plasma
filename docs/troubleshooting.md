# FAQ and troubleshooting

**`plasma-tui not found`.**
`plasma` launches the client next to its own executable. Build both (`cargo build -p plasma-cli -p plasma-tui`), run `./install.sh`, or set `PLASMA_TUI_BIN`.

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
`plasma bfm` (also `plasma memory` or `plasma mem`) forwards to the separate `bfm` executable on `PATH`, with that program's configuration and exit status. Install the BFM CLI separately and ensure `bfm` is executable on `PATH`; Plasma does not fall back to the legacy `memory` executable. Its local daemon record can be absent when BFM runs under a service manager. Check the backend's service status separately; `plasma mcp test bfm` checks Plasma's configured MCP connection, not local daemon ownership or whether a memory was saved. `plasma bfm --help` lists the installed backend's commands. Plasma does not start, reconfigure or migrate the backend automatically.

**Where are the logs?**
The TUI writes `~/.local/share/plasma/log/tui.log`; transcript bodies are left out unless `PLASMA_LOG_TRANSCRIPT=1`.

## Server diagnostics

Server diagnostics are off by default. Start a new server with `PLASMA_LOG=info plasma` for lifecycle, retry and provider failure records, or `PLASMA_LOG=debug plasma` for request operations, step and tool timing, provider response status and token counts. Run `plasma stop` first if a server is already running. Foreground `plasma serve` writes diagnostics to stderr; a detached server appends them to `$XDG_DATA_HOME/plasma/log/server.log` (otherwise `~/.local/share/plasma/log/server.log`). The file is mode 0600 and rotates to `server.log.1` at the next detached start after exceeding 5 MiB, not during a run. Service output follows its service manager instead; set `PLASMA_LOG` in the service environment and restart it.

Diagnostic records are JSON lines with `time_ms` (Unix milliseconds), `level`, `component` and `data`. They exclude prompts, responses, tool arguments and output, credentials, URLs, request paths and free-form errors; provider failures report a category or HTTP status instead. The file can also contain ordinary server startup output and errors, which are not these structured records. The TUI log and its separate transcript opt-in are unchanged.
