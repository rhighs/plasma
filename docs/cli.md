# CLI reference

```text
plasma [-c|--continue] [-s|--session <id>] [--inline]
plasma serve [--port <n>]
plasma login chatgpt
plasma logout chatgpt
plasma aclp list [--json]
plasma aclp add <name> <url> [--event <e>]... [--delivery request|notification] [--deadline-ms <n>] [--token-env <VAR>] [--global]
plasma aclp remove|enable|disable|test <name>
plasma doctor
plasma sessions [--limit <n>] [--json]
plasma trace <id|last> [--json]
plasma insights [--since 7d] [--dir <path>] [--json]
plasma --version
```

| Command | Description |
|---|---|
| `plasma` | Start the kernel and server in this process and open the TUI in the current directory. A second `plasma` on the same data directory attaches to the first one's server through `server.json`. |
| `-c`, `--continue` | Continue the last session. |
| `-s`, `--session <id>` | Continue a specific session. |
| `--inline` | Draw an inline viewport instead of the alternate screen. The terminal's own selection copies raw cells there, borders included; fullscreen selects content only. |
| `plasma serve [--port <n>]` | Run the server without the TUI. |
| `plasma login chatgpt` | Log in with a ChatGPT subscription (browser and localhost callback, or paste the redirect URL). `/login chatgpt` does the same inside the TUI. |
| `plasma logout chatgpt` | Remove the ChatGPT token. |
| `plasma aclp ...` | Manage ACLP servers in `config.toml`. `add` writes a `[[aclp]]` block into the project's `.plasma/config.toml` (`--global`: `~/.plasma`) without touching other text. Without `--event` it reads the server's `/.well-known/aclp` discovery document and binds the guarded events it answers as requests, else the events it accepts as notifications. It then sends the protocol's `client.registered`; `remove` sends `client.unregistered`. `test` reads the discovery document and runs the handshake, printing latency. A project's servers apply after `plasma trust`. |
| `plasma doctor` | Print versions, paths, cells and their credential state, the default model, rule count and the first-request token estimate. |
| `plasma sessions`, `trace`, `insights` | Past sessions, one session's steps and tool calls, and where tokens were wasted; read-only, safe while `plasma` runs. See [insights](insights.md). |

| Environment | Effect |
|---|---|
| `PLASMA_MODEL` | Default `<cell>/<model>`, over `model` in `config.toml`. |
| `PLASMA_TUI_BIN` | The `plasma-tui` binary to launch, instead of the one next to `plasma`. |
| `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME` | Base directories for config, data and client state. |
| `<CELL>_API_KEY` | The key a cell reads, for example `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`. |

On exit `plasma` restores the terminal (screen, cursor, mouse, paste, focus, keyboard mode and title) and prints one line, `plasma -s <session id>`, the command that resumes the session. New session ids are UUIDs; sessions created earlier keep their `ses_` ids. `plasma trace` also takes a unique prefix of an id; `-s` takes the whole id. A session with no messages prints nothing, and neither does a relaunch or a kill by signal. Fullscreen leaves the shell's screen untouched; `--inline` erases what it drew that is still on screen.

## Colour in command output

`doctor`, `sessions`, `trace`, `insights`, `aclp list|test`, error lines and the exit line use plain 16-colour SGR codes, and only when the stream is a terminal, `NO_COLOR` is unset or empty, `TERM` is not `dumb` and `PLASMA_COLOR` is not `mono`, `none` or `off`. Piped output and `--json` carry no escape bytes. Colour carries state only, as in the TUI: green is ok, ready or enabled; yellow is a warning, a hint or a state still moving (running, untrusted, no credential); red is a failure or an error. Cyan marks what you copy (session ids and the resume command), bold marks headings and the first column, and dim marks detail such as paths, URLs, ages and token counts.

Inside tmux, `plasma` names its window `plasma` while it runs.
