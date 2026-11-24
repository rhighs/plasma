# CLI reference

`plasma --help` (also `-h` and `help`) prints the commands in groups: Start, Run, Server, Inspect, Configure and Maintain, then the global options. `plasma <command> --help` prints that command's usage, description, options and an example. Both answer with exit code 0 and never start a server or touch state; headings are bold only on a terminal with `NO_COLOR` unset.

```text
plasma [-c|--continue] [-s|--session <id>] [--inline] [--yolo]
plasma run [--model <cell>/<model>[#effort]] [--dir <path>] [-w|--worktree[=<name>]] [--archived] [-c|--continue] [-s|--session <id>] [--json] [--yolo] [<prompt>... | -]
plasma ask [--model <cell>/<model>[#effort]] [--max-chars <n>] [--json-schema <json|path>] [--yolo] [<prompt>... | -]
plasma serve [--port <n>] [--yolo]
plasma stop [--force]
plasma login chatgpt|<provider>
plasma logout chatgpt|<provider>
plasma aclp list [--json]
plasma aclp add <name> <url> [--event <e>]... [--delivery request|notification] [--deadline-ms <n>] [--token-env <VAR> | --token-file <path>] [--global]
plasma aclp endurance [--person]
plasma aclp remove|enable|disable|test <name>
plasma mcp list [--json]
plasma mcp add <name> (--url <url> [--header 'Name: value']... | --command <cmd> [--arg <a>]... [--env K=V]...) [--global|--project] [--tools a,b] [--timeout-s <n>]
plasma mcp remove|enable|disable|test|login|logout <name>
plasma mcp import [--from codex|opencode|endurance|all] [--yes]
plasma mcp endurance [--person]
plasma stem list [--json] | new | run|logs|pause|resume|edit <name> | rm <name> [-y]
plasma service install|uninstall [--dir <path>] | status
plasma update
plasma init
plasma trust [--list]
plasma config [--prompt]
plasma config get <key> | set <key> <value> | path
plasma doctor
plasma sessions [--limit <n>] [--json]
plasma trace <id|last> [--json]
plasma incident <session-id|last> --output <new-file>
plasma insights [--since 7d] [--dir <path>] [--json]
plasma profile [--samples <1-30>] [--json]
plasma --version
```

| Command | Description |
|---|---|
| `plasma` | Open the TUI in the current directory, as a client of the persistent background server. It attaches to the server registered in `server.toml` when one answers, else starts `plasma serve` detached (own session, no terminal, output appended to `~/.local/share/plasma/log/server.log`, rotated at 5 MB) and waits up to 15 s for it. Leaving the TUI by `/exit`, SIGTERM, SIGHUP, closing the terminal or a crash never stops the server: running turns, subagents and workflows continue, and `plasma -s <id>` or the next `plasma` picks them up. |
| `-c`, `--continue` | Continue the last session. |
| `-s`, `--session <id>` | Continue a specific session. |
| `--inline` | Draw an inline viewport instead of the alternate screen. The terminal's own selection copies raw cells there, borders included; fullscreen selects content only. |
| `plasma run <prompt>` | Run one prompt without the TUI against the same background server (started when none runs). The answer streams to stdout; reasoning and tool calls are terse lines on stderr, and the last stderr line is `plasma -s <id>`. See the options below. |
| `plasma ask <prompt>` | Like `run` in an archived session, but prints only the final reply to stdout and nothing else. `--max-chars <n>` asks for a reply under `n` characters and cuts prose that runs over. `--json-schema` (inline JSON or a file) asks for JSON matching the schema, validates it, sends up to two corrections, and prints the compact JSON; it fails when the reply never matches or is over `--max-chars`. |
| `plasma serve [--port <n>]` | Run the server in the foreground without the TUI. It ends on ctrl+c or SIGTERM (running work stops, the registration is removed), never because clients disconnect. |
| `plasma stop [--force]` | SIGTERM the background server and wait up to 15 s for it to end, which stops every session it runs. `--force` sends SIGKILL, and only to a pid that `ps` shows as the registered server: the registration's owner, started before it was written, running the executable it names. Says `no server running` and exits 0 when there is none. On Windows both forms run `taskkill /T /F` on a pid whose image name matches. |
| `plasma update` | Install the latest development commit: sync the dev checkout under the data dir to `origin/main` (cloning it when missing), run its `install.sh`, and stop a managed server so its service restarts it on the new build. A build of a tagged `vX.Y.Z` commit reports `X.Y.Z`; every other commit reports `X.Y.Z-dev.<commits>+<sha>`. |
| `plasma login chatgpt` | Log in with a ChatGPT subscription (browser and localhost callback, or paste the redirect URL). `/connect chatgpt` does the same inside the TUI. |
| `plasma login <provider>` | Store an API key for a key provider such as `gemini`, `opencode-go`, `openrouter` or an installed cell, read from stdin or typed without echo, through the running server (started when none runs), like `/connect <provider>` in the TUI. It is kept in the data directory's `credentials/<provider>`, readable only by you, and is used when the provider's environment variable is unset. |
| `plasma logout chatgpt\|<provider>` | Remove the ChatGPT token or the stored key. |
| `plasma aclp ...` | Manage ACLP servers in `config.toml`. `endurance` adds this machine's Endurance (`<url>/api/aclp`, its `/.well-known/aclp` events, the agent credential as `token_file`). `--token-file <path>` reads the bearer token from a mode 0600 file instead of an environment variable. `add` writes a `[[aclp]]` block into the project's `.plasma/config.toml` (`--global`: `~/.plasma`) without touching other text. Without `--event` it reads the server's `/.well-known/aclp` discovery document and binds the guarded events it answers as requests, else the events it accepts as notifications. It then sends the protocol's `client.registered`; `remove` sends `client.unregistered`. `test` reads the discovery document and runs the handshake, printing latency. A project's servers apply after `plasma trust`. |
| `plasma mcp ...` | Manage MCP servers in `config.toml`, edit-preserving, default layer `~/.plasma` (`--project`: this project's `.plasma`, which applies after `plasma trust`). A header or `--env` value is a `${VAR}` reference, `@file:PATH`, or a literal: a literal is kept in `<data>/credentials/mcp-<server>-<name>` (mode 0600) and `config.toml` holds `${file:PATH}`, so `--header 'Authorization: Bearer ...'` never lands in the config (it does land in your shell history; prefer `@file:` or `${VAR}`). `import` lists the servers Codex (`[mcp_servers]`), opencode (`opencode.json`) and Endurance configure, skipping names already set, SSE or OAuth-only entries and unreadable ones with the reason, and writes them with `--yes`. `endurance` writes `[mcp.endurance]` from `~/.config/endurance/config.json` with the agent credential (`--person`: the person token) as a `${file:}` reference, then connects and prints the tool count. `test` connects one server and prints its tool count. A running server applies every change at once. `login` and `logout` log in to or out of a remote server that answers 401 (OAuth, see [settings](settings.md#mcp-servers)); `list` shows `needs auth` for it. |
| `plasma config get\|set\|path` | Read or change `model`, `effort`, `yolo`, `web.allow_private`, `web.search.provider`, `web.search.key_env` or `web.search.url` in `~/.plasma/config.toml`, in place. `set` runs the startup parser and puts the file back when it refuses. `plasma config` alone still shows the effective settings. |
| `plasma doctor` | Print versions, the server (the line starts `answering <latency>`, `not answering (<reason>)` with a reason such as `no answer in 5s`, `not reachable` or `the registration is unusable`, or `not running (starts with the next plasma)`, then pid, URL, uptime, yolo and sessions running; the latency is how long one probe took, so a busy host reads as seconds, and only `not answering` is a failed probe), paths, cells and their credential state, the default model, rule count and the first-request token estimate. |
| `plasma profile` | Measure the latencies a user feels, against a stack it builds itself: a temporary directory with a store seeded with three synthetic sessions (32, 1025 and 5000 messages), an in-process server on a loopback port, and a local replay provider that answers every model call with one short reply. It never opens, copies or changes your data directory, reads no `config.toml` and talks to no running server; the temporary directory is removed when it ends. Each sample (default 3, `--samples <1-30>`) times opening the seeded store, opening the kernel, the server answering its first request, `session.list`, each session's first 64-message page, its newest 200-message page (the page a session switch loads) and the walk through all its pages (what the TUI does when you switch sessions), and a turn from prompt to its first event and first text delta. It prints the median, minimum and maximum in milliseconds; `--json` prints every sample in microseconds. |
| `plasma incident` | Save a local, metadata-only incident snapshot without talking to the server. |
| `plasma sessions`, `trace`, `insights` | Past sessions, one session's steps and tool calls, and where tokens were wasted; read-only, safe while `plasma` runs. See [insights](insights.md). |

`plasma run` options and behaviour:

- The prompt is read from stdin when it is `-` or missing.
- `--model` and `--dir` (default: the current directory) pick the model and where the session runs; `-c` and `-s` resume.
- It waits for the turn and for the background shells, subagents and workflow runs it started (their notifications start follow-up turns) until the session has stayed idle for 1.5 s, then exits 0, or 1 when the last turn failed.
- SIGINT or SIGTERM interrupts the session and cancels its tasks (exit 130 or 143).
- `--json` prints every event of the session as one JSON line and ends with `{"type":"run.finished","outcome":...}`.
- `-w` runs in a new detached git worktree, a sibling directory `<repo>-<name>` (default name `run-<ms>`) that is kept; it cannot be combined with `-c` or `-s`.
- `--archived` marks the session archived so `session.list` (the `/sessions` list) hides it unless `archived=true` is asked for.
- A run has no one to ask: a permission ask is denied with a line on stderr, and a question is cancelled, unless `--yolo` (or a `yolo` server) approves them; deny rules and safety checks still apply.

| Environment | Effect |
|---|---|
| `PLASMA_MODEL` | Default `<cell>/<model>`, over `model` in `config.toml`. |
| `PLASMA_TUI_BIN` | The `plasma-tui` binary to launch, instead of the one next to `plasma`. |
| `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME` | Base directories for config, data and client state. |
| `<CELL>_API_KEY` | The key a cell reads, for example `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`. |

The server reads its configuration (`config.toml`, MCP servers, web search, ACLP servers, cells, environment variables such as API keys) once, when it starts. `plasma mcp` and `plasma aclp` changes, and the `/mcp` and `/aclp` lists, apply to the running server at once. After changing anything else, or reinstalling `plasma`, run `plasma stop` and then `plasma`. A `plasma` newer than the running server prints `plasma: the running server is older than this binary; run plasma stop to restart it` on stderr and keeps using the server. `--yolo` is a server property: a launch whose mode differs from the running server's is refused until `plasma stop`. On Windows the server is detached the same way and `plasma stop` ends it with `taskkill`; see [platforms](platforms.md).

On exit `plasma` restores the terminal (screen, cursor, mouse, paste, focus, keyboard mode and title); when a signal kills the TUI, `plasma` resets all of these but the title. It prints one line, `plasma -s <session id>`, the command that resumes the session. New session ids are UUIDs; sessions created earlier keep their `ses_` ids. `plasma trace` also takes a unique prefix of an id; `-s` takes the whole id. A session with no messages prints nothing, and neither does a relaunch or a kill by signal. Fullscreen leaves the shell's screen untouched; `--inline` erases what it drew that is still on screen.

Use `plasma incident <session-id|last> --output ./incident.json` while work is still running. On Unix this creates a new file with mode `0600`; it never overwrites an existing file, starts or signals a process, or makes a network request. `last` selects the most recently updated root session. Keep the bundle private: it still contains internal IDs and timing metadata.

The bundle includes one read-only store snapshot: the latest 32 message headers, session status and durable event cursors, the active recorded turn and step, retry breadcrumbs, unfinished tool-part count, recorded unresolved permission/question counts (up to 64 request events per active turn), and up to 16 direct child sessions. An open step is not proof a provider call is in flight, and unfinished tool parts can be queued rather than running. It records the capture CLI version and the unverified server registration PID/version. It samples the last 16 KiB of each current server and TUI log separately, returning at most 16 allowlisted breadcrumbs per file; they can be stale or belong to another session. It never includes prompt, response, tool, error, credential, or raw log text.

On Unix the TUI also publishes a private `tui-incident.json` in the Plasma data directory, at most once a second while a session is selected. Capture uses only a sample for the selected session that is no more than five seconds old. The latest writer wins across TUIs; this is not a client inventory, a liveness check, or an atomic read with the store. A sample can remain briefly after the TUI exits or switches away. It reports the TUI's PID (unverified), screen mode, connection state and reconnect attempt, and the session status as seen by the reducer. `observed_session_seq` is the largest durable aggregate sequence the TUI saw for its selected session since selection, reconnect or stream reset; it is null until observed and does not prove complete delivery.

The TUI sample also reports whether its transcript is loaded or truncated, how many messages it retained, the fullscreen scroll offset, and its pending request count. It does not capture transcript text or request details. The store distinguishes a recorded provider attempt in flight from an open step, and a running tool from a queued tool. These are recorded states, not process liveness checks. Verified process identities and global client and server SSE delivery cursors are still unavailable. Neither the store watermark nor the observed aggregate sequence is a global SSE cursor.

## Migrating the macOS LaunchAgent

`plasma service install` checks for `to.superaligned.plasma.plist` in both `~/Library/LaunchAgents` and `/Library/LaunchAgents`. It also checks for the legacy job in your `user/<uid>` and `gui/<uid>` launchd domains. A legacy plist, a loaded legacy job, or an unexpected check failure blocks installation, even if the system LaunchDaemon is already loaded. The check leaves the old job and any plists in place.

When you can stop the old managed server, run the `launchctl bootout` command printed for each loaded target. Move each reported plist outside the LaunchAgents directories so it cannot load at the next login. Moving a plist out of `/Library/LaunchAgents` may require administrator privileges and affects future logins for all users. Resolve any reported check errors, then rerun `plasma service install`.

`plasma service install --dir <path>` writes the service files for inspection without querying launchd. `plasma service uninstall --dir <path>` removes only those files.

## Restoring sessions with tmux

The [tmux-assistant-resurrect fork](https://github.com/rhighs/tmux-assistant-resurrect) saves each Plasma pane's active session and restores it with `plasma --session <id>`. Configure it alongside tmux-resurrect and tmux-continuum. Rebuild and relaunch Plasma after installing support; clients already running do not publish this state.

Inside tmux, the TUI writes the pane-local `@plasma-session` option as JSON containing its `pid` and current `session_id`. It updates on session switches and writes a null session on the home screen. The plugin checks the live TUI PID before saving, so an old pane value cannot restore a session after the client exits. It does not guess from the most recent session or restore the detached server.

## Colour in command output

`doctor`, `sessions`, `trace`, `insights`, `profile`, `aclp list|test`, error lines and the exit line use plain 16-colour SGR codes, and only when the stream is a terminal, `NO_COLOR` is unset or empty, `TERM` is not `dumb` and `PLASMA_COLOR` is not `mono`, `none` or `off`. Piped output and `--json` carry no escape bytes. Colour carries state: green is ok, ready or enabled; yellow is a warning, a hint or a state still moving (running, untrusted, no credential); red is a failure or an error. Cyan marks what you copy (session ids and the resume command), bold marks headings and the first column, and dim marks detail such as paths, URLs, ages and token counts.
