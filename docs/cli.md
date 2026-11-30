# CLI reference

Running `plasma` opens the terminal UI in your current directory. `plasma run` and `plasma ask` execute a single prompt from the shell without launching the UI. All three execute inside one foreground process and write session logs locally. Run `plasma --help` or `plasma <command> --help` for full option lists.

## Interactive sessions

```sh
plasma
plasma --inline
plasma --continue
plasma --session <id>
```

Open `/sessions` inside the TUI to browse past conversations. `-c` (`--continue`) reopens the newest session, and `-s` (`--session`) loads a specific ID. Quitting ends any running work while keeping the conversation saved on disk; reopening a session loads history rather than reattaching to an earlier process.

## One-shot prompts

| Command | Behavior |
| --- | --- |
| `plasma run <prompt>` | Streams the answer to stdout and writes reasoning, tool progress, and a `plasma -s <id>` resume line to stderr. Pass `--json` to emit newline-delimited JSON events instead. |
| `plasma ask <prompt>` | Prints only the final reply to stdout in an archived session. Supports `--max-chars <n>` to cap reply length and `--json-schema <json-or-file>` to validate structured output. |

Both commands read from stdin when `<prompt>` is omitted or `-`.

Useful flags:

- `--model <provider>/<model>` (optionally `#<effort>`) overrides the default model.
- `plasma run -s <id> <prompt>` or `-c` sends a follow-up to an existing session.
- `--dir <path>` runs inside another directory, and `-w` / `--worktree[=<name>]` launches inside a detached git worktree.
- `--archived` hides the session from the default `/sessions` listing.
- `--private` disables checkout memory for this invocation.

Permission prompts default to YOLO mode (`yolo = true`), which automatically approves ask rules while still enforcing deny rules and tool safety checks. Pass `--ask` (or set `yolo = false` globally via `/settings` or `plasma config set yolo false`) to require approvals; in headless `run`/`ask` invocations, unapproved asks are denied instead of blocking. Pass `--yolo` to force YOLO mode for a single invocation.

## Configuration and maintenance

| Command | Purpose |
| --- | --- |
| `plasma login <provider>` / `plasma logout <provider>` | Save or remove provider credentials. Use `chatgpt` for subscription OAuth, or a provider name for an API key. |
| `plasma mcp` | List, add, remove, enable, disable, test, OAuth-login, or import (`codex`, `opencode`) MCP servers. See [MCP servers](settings.md#mcp-servers). |
| `plasma init` / `plasma trust` | Scaffold `.plasma/config.toml` or trust a project's allow rules and MCP servers (`--list` shows trusted directories). |
| `plasma config` | Inspect effective settings, read or update keys in `~/.plasma/config.toml` (`get`, `set`, `path`), or pass `--prompt` to print the assembled system prompt. |
| `plasma doctor` | Print version, resolved paths, providers and credential status, active model, rule count, MCP server status, and first-request token estimate. |
| `plasma update` | Check (`--check`) or install updates from the `stable` or `dev` channel, or build from a local checkout (`--source <dir>`). |

See [settings](settings.md) for file locations, `PLASMA_MODEL`, and environment variables. Restart `plasma` after editing config files or environment variables on disk.

## Command output color

CLI subcommands (`doctor`, `config`, `mcp`, help pages) respect `NO_COLOR`, `PLASMA_COLOR`, and non-TTY stdout, falling back to plain 16-color ANSI output without a full TUI palette.
