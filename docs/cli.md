# CLI reference

Running `plasma` opens the terminal UI in your current directory. `plasma run` and `plasma ask` execute a single prompt from the shell without launching the UI, `plasma acp` serves the Agent Client Protocol (ACP v1 and v2) over stdio, and `plasma serve` runs a foreground local HTTP model gateway. All modes execute inside one foreground process; agent modes write session logs locally (`plasma serve` forwards provider calls only and keeps no sessions). Run `plasma --help` or `plasma <command> --help` for full option lists.

`plasma sandbox` works in any directory. From home or outside a Git worktree, it starts empty and does not import host files. Use `plasma sandbox diff <id>` to export work from it. Inside a Git worktree it imports tracked files under the current directory and can apply changes back there. The sandbox input has a blue outline and the status bar shows its image.

Shell and file tools run in the container, and child agents share that workspace. By default, new interactive sandboxes use Docker's `default` network and make configured MCP tools available to the model. These settings are independent:

- `--no-net` (alias for `--network none`) turns off container networking. HTTP MCP requests still run on the host, using the server's configured headers or host-side authentication. Model requests also stay on the host.
- `--no-mcp` turns off all MCP servers without changing Docker networking. Use both flags to turn off both.
- Stdio MCP commands run inside the container, so their executables must be installed in the image. Plasma starts them in `/workspace` with a clean environment (`PATH` and `HOME` only). Servers that require a host working directory or explicit `env` variables are listed but disabled.

`plasma sandbox status <id>` shows the saved Docker network and MCP policy. `plasma sandbox resume <id>` reuses both, loading current server settings from the original directory for new sandboxes. Older records keep their saved network and their previous stdio-only MCP policy. Cancelling an active Docker tool can stop the shared container. Quitting keeps it for `resume` or `diff`; `discard` removes it. `discard` also clears the saved record when the container is already gone. If the Docker context now reaches a different daemon, it asks to forget only the local record and leaves the container on the original daemon.

`diff` and `apply` skip linked folders and nested Git repositories that the workspace's ignore files exclude, such as those in `.venv` or `node_modules`. They refuse ones that are not ignored, and the error names the path.

Use `plasma sandbox --temp` for a throwaway session with the same connectivity options. Leaving the TUI removes its container and local sandbox record without applying changes to the host. There is nothing to resume or diff afterward. If Plasma is forcibly killed or Docker is unavailable during cleanup, use `plasma sandbox list` and `plasma sandbox discard <id>` to recover.

A regular host session can also use the `agent` tool to delegate one foreground task to Docker:

```json
{"isolation":"docker","description":"Check the example","prompt":"Write and run the example in /workspace; return the output."}
```

The parent stays in its current directory. The child starts in an empty `/workspace` with no network or host mounts and uses the parent's provider on the host. The parent receives the child's reply, not its files. Finishing or cancelling the task removes the dedicated container. Set its image in the [host sandbox settings](settings.md#default-docker-image).

## Interactive sessions

```sh
plasma
plasma --inline
plasma --continue
plasma --session <id>
```

Open `/resume` inside the TUI to browse past conversations. `-c` (`--continue`) reopens the newest session, and `-s` (`--session`) loads a specific ID. Quitting ends any running work while keeping the conversation saved on disk; reopening a session loads history rather than reattaching to an earlier process.

## One-shot prompts

| Command | Behavior |
| --- | --- |
| `plasma run <prompt>` | Streams the answer to stdout and writes reasoning, tool progress, background task transitions (`task <title>: <status>`), and a `plasma -s <id>` resume line to stderr after opening the session. An error may appear after the resume line. Pass `--json` to emit newline-delimited JSON events (including owned `task.updated` events); once the turn settles and its session outcome is read, it emits a final `run.finished` frame. Under load, `--json` can skip `session.text.delta` events, but `session.text.ended` always has the full text. Startup failure, interruption, or event-stream loss can end the process before that frame, so callers must also handle process exit without a terminal JSON event. |
| `plasma ask <prompt>` | Prints only the final reply to stdout in an archived session. Supports `--max-chars <n>` to cap reply length, `--json-schema <json-or-file>` to validate structured output, and `--mcp` to enable configured MCP servers. A failed turn prints its error and a `plasma -s <id>` hint to stderr and exits 1. |
| `plasma acp` | Runs a foreground Agent Client Protocol (ACP v1 and v2) server over stdin/stdout for editors such as Zed. See [ACP](acp.md). |

Both `run` and `ask` read from stdin when `<prompt>` is omitted or `-`. Both accept `--dir <path>` to set the working directory and `--model <provider>/<model>` (optionally `#<effort>`) to override the default model.

With `run`, use `-s <id>` or `-c` to follow up in an existing session, or `-w` / `--worktree[=<name>]` to start in a new detached git worktree. Pass `--archived` to hide the session from the default `/resume` listing. `ask` always starts a fresh, archived session.

```sh
plasma run --worktree 'Review the latest commit'
plasma ask --dir ./src --max-chars 200 'What does this directory contain?'
```

If the reader of stdout goes away (for example `plasma run --json ... | head -2`), `run` and `ask` cancel the turn, stop its tools and exit 141. Redirect stdout to `/dev/null` to let the turn finish without output. On Windows the turn stops at the next write.

Tool calls execute directly without permission prompts.

## Local model gateway

`plasma serve` runs a foreground local HTTP gateway exposing your configured model providers as OpenAI chat completions (default), Anthropic messages, or OpenAI responses (`--api`). It forwards provider calls only — no agent loop, no tool execution, and no stored sessions. See [Gateway](serve.md).

## Configuration and maintenance

| Command | Purpose |
| --- | --- |
| `plasma login <provider>` / `plasma logout <provider>` | Save or remove a provider API key. `login` reads the key from a prompt, or from stdin when piped. `logout` exits 1 when no key was saved. |
| `plasma mcp` | List, add, remove, enable, disable, test, or OAuth-login MCP servers. `plasma mcp logout <name>` exits 1 when no login was saved. See [MCP servers](settings.md#mcp-servers). |
| `plasma init` | Scaffold `.plasma/config.toml` in the current directory. |
| `plasma config` | Inspect effective settings, read or update keys in `~/.plasma/config.toml` (`get`, `set`, `unset`, `path`), or pass `--prompt` to print the assembled system prompt. |
| `plasma doctor` | Print version, resolved paths, providers and credential status, active model, resource limits, MCP server status, and first-request token estimate. |

See [settings](settings.md) for file locations, `PLASMA_MODEL`, and environment variables. Restart `plasma` after editing config files or environment variables on disk.

## Command output color

CLI subcommands (`doctor`, `config`, `mcp`, `sandbox`, help pages) respect `NO_COLOR`, `PLASMA_COLOR`, and non-TTY stdout, falling back to plain 16-color ANSI output without a full TUI palette.

`--json-schema` supports only `type`, `enum`, `required`, `properties`, and `items` declarations (including nested schemas), plus boolean schemas. Supported types are object, array, string, number, integer, boolean, and null. Other keywords and malformed declarations are rejected before the `ask` turn starts.
