# CLI reference

`plasma` opens the terminal UI in the current directory. `plasma run` and `plasma ask` each run a prompt without opening the UI. All three run in the foreground and store sessions locally. See `plasma --help` or `plasma <command> --help` for the full options.

## Start or reopen a session

```sh
plasma
plasma --inline
plasma --continue
plasma --session <id>
```

Use `/sessions` in the UI to find a saved session. `--continue` (`-c`) selects the latest session; `--session` (`-s`) takes the full ID. Exiting ends active work, but leaves the saved conversation available. Reopening the conversation doesn't reattach to a running process.

## Run a prompt

| Command | Output |
|---|---|
| `plasma run <prompt>` | Streams the reply to stdout. Reasoning, tool activity and the resume command go to stderr. `--json` streams JSON events instead. |
| `plasma ask <prompt>` | Prints the final reply to stdout. `--max-chars <n>` bounds the reply length and `--json-schema <json-or-file>` validates structured output. |

Both commands read stdin if the prompt is missing or `-`. Pass `--model <provider>/<model>` to override the configured model. Use `plasma run -s <id> <prompt>` to send a follow-up in a saved session. `plasma run --dir <path>` sets the working directory, and `--worktree[=<name>]` opens a separate git worktree. Use `--archived` to omit a run from the default session list.

YOLO mode is on by default (deny rules and tool safety checks still apply). Pass `--ask` (or set `yolo = false` globally via `/settings` or `plasma config set yolo false`) to require permission approvals; without the UI, unapproved asks are denied instead of hanging. Pass `--yolo` to force YOLO for one invocation.

## Configure and inspect

| Command | Use |
|---|---|
| `plasma login <provider>` / `plasma logout <provider>` | Store or remove a provider credential. Use `chatgpt` for subscription login. |
| `plasma mcp` | Manage MCP servers. See [extensions](extensions.md). |
| `plasma init` / `plasma trust` | Set up configuration and trust a project's rules. |
| `plasma config` / `plasma config --prompt` | Show effective settings or the system prompt. |
| `plasma doctor` | Inspect paths, providers and local configuration. |

See [settings](settings.md) for configuration paths, `PLASMA_MODEL` and environment overrides. After changing settings in files or the environment, exit Plasma and start it again.
