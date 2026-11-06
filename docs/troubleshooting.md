# FAQ and troubleshooting

**Does it ever ask before running a command?**
No. Rules that would ask run as allow. Add `deny` rules for anything that must never happen (see [Autonomy and permissions](features.md#autonomy-and-permissions)).

**`plasma` says `plasma-tui is not installed` or reports a version mismatch.**
The CLI needs the Rust client next to it, built from the same revision. Run `bun run build` (it runs `cargo build --release -p plasma-tui` and copies the binary into `packages/cli/dist/`), or set `PLASMA_TUI_BIN` to a binary you built.

**`TERM=dumb cannot run the interactive client`.**
The TUI needs cursor addressing. Run it from a real terminal, or set `TERM=xterm-256color`. `plasma run` works without a terminal.

**Esc doesn't stop the agent.**
That is intended: `esc` only closes things. `ctrl+c` interrupts.

**Shift+Enter sends the prompt instead of adding a line.**
Your terminal sends a bare Enter. Use `ctrl+j` or `alt+enter`, or in tmux 3.2+ run `set -s extended-keys on`. See [Terminal notes](features.md#terminal-notes).

**A copy is reported as unconfirmed.**
The TUI copies with OSC 52, which terminals never acknowledge. In tmux, `set -g set-clipboard on`. Selecting with the mouse always works: the TUI never captures the mouse.

**Old output from another session is still above the prompt.**
Your terminal or multiplexer ignores the scrollback-clear sequence (`CSI 3 J`) sent on a session switch. Clear it with the terminal's own command.

**The background server fails to start: port in use.**
Another process holds the channel's port (49376 for the installed binary). Pick another with `plasma service set port <port>`, or run `plasma --standalone`.

**I rebuilt, but the old version is still running.**
Every build has its own version (`0.1.0+<commit>`). The next `plasma` launch replaces a server running a different build. To force it, `plasma service restart`.

**A second `plasma serve` fails with a database lock error.**
One server owns a data directory at a time. Use the running service, or point the second one at other data (`PLASMA_DB`, or `XDG_DATA_HOME`).

**Can I work on plasma with plasma?**
Yes. The installed binary uses channel `stable`; `bun run dev` uses `local`. They keep separate databases, servers and ports.

**My OpenCode config isn't picked up.**
plasma doesn't read `opencode.json` or `~/.config/opencode`. Copy it to `~/.config/plasma/plasma.json`. Skills and commands under `.opencode/` do load.

**A workflow stopped after a restart.**
Runs that were running when the server stopped are marked paused. Open the run from `ctrl+w` and press `p` to resume from the journal.

**Ultra's verify step keeps failing.**
It stops after 3 repairs. Check `workflow.verify` in `plasma.json` and run the commands yourself. Without verify commands, Ultra uses the planner's suggestions.

**The model list is out of date.**
The catalog is a bundled snapshot. Set `PLASMA_MODELS_FETCH=1` to refresh it from models.dev, or add the model under `providers.<id>.models`.

**An MCP server shows as failed.**
`plasma mcp list` shows its status and error.

**The database is large.**
Finished workflow runs are pruned after 30 days (see [`database`](configuration.md#database)), and the file is vacuumed when a pass deletes anything. `plasma session prune --older-than 30` deletes old sessions; then stop the service and run `plasma db vacuum`. Undo snapshots are pruned after 14 days on their own.

**Where are the logs?**
`~/.local/share/plasma/log/plasma.log` (`plasma-local.log` for source runs) for the CLI and server; `plasma --standalone --print-logs` prints them to stderr. The TUI writes `~/.local/share/plasma/log/tui.log`; transcript bodies are left out unless `PLASMA_LOG_TRANSCRIPT=1`.
