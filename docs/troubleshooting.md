# FAQ and troubleshooting

**`plasma-tui not found`.**
`plasma` launches the client next to its own executable. Build both (`cargo build -p plasma-cli -p plasma-tui`), run `./install.sh`, or set `PLASMA_TUI_BIN`.

**A prompt fails with "no model selected" or "unknown provider".**
The client opens the `/models` picker with your prompt kept, and sends it after you pick; the pick is remembered in `state.json` for new sessions. With no connected provider it says so: `/connect chatgpt`, or `/login <cell> <key>`. To set a default for every client, put `model = "<cell>/<model>"` in `~/.plasma/config.toml` (or a project's `.plasma/config.toml`) or set `PLASMA_MODEL`, and make sure the cell exists and has a credential. `plasma doctor` lists every cell and whether it has one.

**My old `plasma.jsonc` model is not used.**
The Rust build reads `config.toml` only. `plasma doctor` names a `plasma.jsonc` default model that no cell provides; add a cell for that provider.

**`TERM=dumb cannot run the interactive client`.**
The TUI needs cursor addressing. Run it from a real terminal, or set `TERM=xterm-256color`.

**Esc doesn't stop the agent.**
That is intended: `esc` only closes things. `ctrl+c` interrupts.

**Shift+Enter sends the prompt instead of adding a line.**
Your terminal sends a bare Enter. Use `ctrl+j` or `alt+enter`, or in tmux 3.2+ run `set -s extended-keys on`.

**A copy is reported as unconfirmed.**
The TUI copies with OSC 52, which terminals never acknowledge. In tmux, `set -g set-clipboard on`.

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

**Where are the logs?**
The TUI writes `~/.local/share/plasma/log/tui.log`; transcript bodies are left out unless `PLASMA_LOG_TRANSCRIPT=1`.
