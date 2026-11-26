# CLI reference

`plasma` opens the terminal UI in the current directory. `plasma run` and `plasma ask` each run a prompt without opening the UI. All three run in the foreground and store sessions locally. See `plasma --help` or `plasma <command> --help` for the full options.

## Start or reopen a session

```sh
plasma
plasma --inline
plasma --continue
plasma --session <id>
plasma sessions --json
```

Use `/sessions` in the UI or `plasma sessions` at the shell to find a saved session. `--continue` (`-c`) selects the latest session; `--session` (`-s`) takes the full ID. Exiting ends active work, but leaves the saved conversation available. Reopening the conversation doesn't reattach to a running process.

## Run a prompt

| Command | Output |
|---|---|
| `plasma run <prompt>` | Streams the reply to stdout. Reasoning, tool activity and the resume command go to stderr. `--json` streams JSON events instead. |
| `plasma ask <prompt>` | Prints the final reply to stdout. `--max-chars <n>` bounds the reply length and `--json-schema <json-or-file>` validates structured output. |

Both commands read stdin if the prompt is missing or `-`. Pass `--model <provider>/<model>` to override the configured model. Use `plasma run -s <id> <prompt>` to send a follow-up in a saved session. `plasma run --dir <path>` sets the working directory, and `--worktree[=<name>]` opens a separate git worktree. Use `--archived` to omit a run from the default session list.

Without the UI, a permission prompt cannot be answered interactively. Use rules for unattended runs. `--yolo` bypasses permission prompts for the invocation; deny rules and tool safety checks still apply.

## Configure and inspect

| Command | Use |
|---|---|
| `plasma login <provider>` / `plasma logout <provider>` | Store or remove a provider credential. Use `chatgpt` for subscription login. |
| `plasma mcp` / `plasma aclp` | Manage external integrations. See [extensions](extensions.md). |
| `plasma init` / `plasma trust` | Set up configuration and trust a project's rules. |
| `plasma config` / `plasma config --prompt` | Show effective settings or the system prompt. |
| `plasma doctor` | Inspect paths, providers and local configuration. |
| `plasma sessions` / `plasma trace <id\|last>` / `plasma insights` | List sessions, inspect a session's steps and tools, or report usage. See [insights](insights.md). |

See [settings](settings.md) for configuration paths, `PLASMA_MODEL` and environment overrides. After changing settings in files or the environment, exit Plasma and start it again.
