# Settings

The Rust TUI has no settings page in v1. Settings are files. Runtime behaviour (models, providers, permissions, agents, MCP, hooks, workflows) lives in `plasma.json` and is read by the server; see the [configuration section of the README](../README.md#configuration). This page covers the three files that belong to the terminal client.

| File | Owner | Written by | Read by |
|---|---|---|---|
| `~/.config/plasma/cli.json` | CLI | The CLI only (`packages/cli/src/config`), and you | The CLI and the Rust client |
| `~/.local/state/plasma/state.json` | Rust client | The Rust client only | The Rust client |
| `~/.local/share/plasma/log/tui.log` | Rust client | The Rust client only | You |

## `cli.json`

The CLI owns `cli.json`. It parses, migrates and writes the file (`packages/cli/src/config/config.ts`, `migrate.ts`, `persist.ts`), with an atomic write and mode 0600. The Rust client reads it at startup and never opens it for writing (`crates/plasma-tui/src/config.rs`).

The client finds the file in this order:

1. The text of `PLASMA_CLI_CONFIG_CONTENT`, when set. The CLI also lays this text over the file.
2. `$PLASMA_CONFIG_DIR/cli.json`
3. `$XDG_CONFIG_HOME/plasma/cli.json`
4. `$HOME/.config/plasma/cli.json`

The file is JSONC: comments and trailing commas are accepted. If the file is missing, the client uses defaults. If the file cannot be read or decoded, the client prints `plasma-tui: <path>: <error>; using defaults`, writes the same line to the log, and starts with defaults.

### Keys the Rust client honours

| Key | Effect in the Rust client |
|---|---|
| `keybinds.<id>` | Rebinds the 15 ids listed in the [cheatsheet](cheatsheet.md#rebindable-keys). `"none"` or `false` unbinds. |
| `keybinds.leader` | The first key of a `<leader>` sequence. Only `session.toggle.thinking` accepts a sequence. |
| `theme.name` | Accepted and mapped to the one Console palette. Any name, including old ids such as `darkened`, `catppuccin-mocha` or `plasma-dark`, gives the same result. See [themes](themes.md). |
| `session.thinking` | `show` (default) or `hide`: reasoning visibility the first time a session is shown. `ctrl+x t` overrides it per session. |
| `terminal.title` | `false` stops the terminal-title updates (`plasma` and `plasma · input needed`). Default `true`. |
| `terminal.emoji` | `false` turns role emoji off. Default: on in the `blocks` glyph tier. `PLASMA_EMOJI` wins over it. See [themes](themes.md). |
| `terminal.screen` | `inline` draws an inline viewport under the terminal's scrollback. Default `fullscreen`: the alternate screen, with a transcript that `pageup`, `pagedown` and the mouse wheel scroll, printed back to the main screen on quit. `plasma --inline` and `--fullscreen` override it for one launch, and `/mode`, `/inline` and `/fullscreen` switch while running. |
| `terminal.kitty_keyboard` | `false` never requests the Kitty keyboard protocol. Default `true`: the client requests it only when the startup probe says the terminal supports it. |
| `workflow.large_run.agents` | The projected agent count at which a workflow launch shows the large-run warning. Default `25`. |
| `workflow.large_run.tokens` | The projected token count at which a workflow launch shows the large-run warning. Default `1500000`. |

The client parses `session.grouping`, `session.verbosity`, `session.markdown`, `terminal.copy` and a top-level `model`, but v1 does not act on them. All other keys from earlier clients, for example `tabs.*`, `diff.*`, `animations`, `mouse` and `leader.timeout`, are ignored.

### Retired keybind ids

The CLI keeps every keybind id that older `cli.json` files can contain, so those files still load. Ids marked `reserved: true` in `packages/cli/src/config/keybind-manifest.json` are tombstones: they have no command in any client. The Rust client parses every id and binds only its 15. An unknown or retired id is ignored, never an error. The [cheatsheet](cheatsheet.md#ids-this-client-does-not-bind) lists both groups.

## `state.json`

The Rust client keeps its own state in `state.json` (`crates/plasma-tui/src/state.rs`). It never writes to `cli.json`.

- **Location.** `$XDG_STATE_HOME/plasma/state.json`, else `$HOME/.local/state/plasma/state.json`. This is the same directory as the service registration files.
- **Permissions.** Each write creates a new temporary file with mode 0600, sets 0600 again, then renames it over `state.json`. The write never follows a symlink at the temporary path.
- **Contents.** A versioned envelope (`"version": 1`) with:
  - `approvals`: workflow launch consent, as project directory → workflow name → script digest. An `always` answer in the launch dialog adds an entry. If the script changes, its digest changes, and the client asks again. `/approvals` lists the entries for the current project, and `x` revokes one. See [workflows](workflows.md#launch-approval).
  - `preferences`: `model` and `recent_models`, which the format reserves and v1 does not read or write (the models overlay switches the session's model on the server), and `settings`, which `/settings` and `/theme` write:
    - `screen`: `fullscreen` or `inline`. It wins over `terminal.screen` in `cli.json`; a `--screen` flag wins over it.
    - `thinking`: whether reasoning shows in a newly opened session. It wins over `session.thinking`.
    - `theme`: `auto`, `truecolor`, `256`, `16` or `mono`, the colour tier. `auto` keeps the detection in [themes](themes.md#colour-tier).
- **Failure.** If the file is missing or unreadable, the client starts with no saved approvals and asks again.

## Logs

The client log is `$XDG_DATA_HOME/plasma/log/tui.log`, else `$HOME/.local/share/plasma/log/tui.log` (`crates/plasma-tui/src/logging.rs`).

- The file has mode 0600 and its directory has mode 0700.
- The client redacts every line before it writes it, so a password in a handshake error or an `Authorization` header does not reach the file.
- At 2 MiB the file rotates once, to `tui.log.1`.
- Transcript bodies are not logged unless `PLASMA_LOG_TRANSCRIPT=1` (or `true`). Those lines are redacted too.
- After a panic, the client restores the terminal, then prints `plasma-tui crashed. Diagnostics: <path>`.

The CLI and server logs are separate: `plasma.log` (installed binary) and `plasma-local.log` (source runs) in the same `log/` directory.

## Server-owned Codex and Claude harnesses

Codex and Claude Code harnesses are not client provider accounts. The server's `harness` configuration owns the executable choice, the profile reference and the process lifecycle. The Rust TUI has no harness flows in v1; the desktop GUI ([superaligned-to/plasma-gui](https://github.com/superaligned-to/plasma-gui)) shows the server's availability and controls those sessions through the client API. See [server-owned harnesses](harnesses.md).

## Defaults worth knowing

- A session goal keeps the session working toward it: after each run, a bounded continue prompt starts the next turn (`goal.auto_continue`, on by default). The agent's `goal` tool manages goals.
- Plasma is always autonomous, so there is no permission-prompt setting. An old `session.permissions` key in `cli.json` is ignored.
