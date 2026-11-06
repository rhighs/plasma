# Configuration

plasma reads two kinds of config:

| File | What it holds | Written by |
|---|---|---|
| `plasma.json` / `plasma.jsonc` | The runtime: models, providers, permissions, agents, MCP, hooks, workflows, goals. Read by the server. | You, `plasma mcp add` |
| `~/.config/plasma/cli.json` | The terminal client: keybinds, reasoning default, terminal behaviour. Read by the CLI and the Rust TUI. | You, the CLI |

Both files are JSONC (comments and trailing commas allowed). The server reloads `plasma.json` live; the TUI reads `cli.json` when it starts. The TUI keeps its own state (workflow launch approvals) in `~/.local/state/plasma/state.json`.

**Where `plasma.json` is read from**, lowest to highest precedence (a later source wins key by key):

1. The global config directory `~/.config/plasma/` (or `PLASMA_CONFIG_DIR`): `plasma.json`, then `plasma.jsonc`.
2. The file named by `PLASMA_CONFIG`.
3. `plasma.json(c)` in every directory from the filesystem root down to the working directory, so the nearest one wins.
4. `.plasma/` directories in those same folders. Besides a `plasma.json(c)`, they hold `agent(s)/`, `command(s)/`, `workflows/` and `skill(s)/`.
5. Inline JSON in `PLASMA_CONFIG_CONTENT`.

Rules that apply everywhere:

- **Secrets stay out of the file.** Write `{env:NAME}` to read an environment variable, or `{file:path}` to inline a file (relative to the config file, `~` expanded). Better still, let `plasma auth login` put keys in the credential store.
- **Plural keys are canonical.** `providers`, `permissions`, `agents`, `commands`, `mcp.servers`, `plugins`. OpenCode's singular keys (`provider`, `permission`, `agent`, `command`, flat `mcp.<name>`) still load and are converted.
- **OpenCode config is not read.** `opencode.json`, `.opencode/plasma.json` and `~/.config/opencode` are ignored, so an installed `opencode` keeps its own setup. Only skills and commands under `.opencode/` and `~/.config/opencode/` load (see [Skills and commands](features.md#skills-and-commands)). To carry a config over, copy it: `cp ~/.config/opencode/opencode.json ~/.config/plasma/plasma.json`.
- **See what loaded.** `plasma debug config` lists every config source in order.

## Annotated example

```jsonc
{
  "model": "anthropic/claude-sonnet-4-5",          // provider/model[#variant]
  "model_tiers": {                                 // names workflows and subagents use
    "fast": "openai/gpt-5-mini",
    "standard": "anthropic/claude-sonnet-4-5",
    "strong": "anthropic/claude-opus-4-1#high"
  },

  "providers": {
    "local-vllm": {                                // the shape the Providers wizard writes
      "name": "Local vLLM",
      "package": "@plasma/ai/providers/openai-compatible",
      "settings": { "baseURL": "http://localhost:8000/v1" },   // localhost: models are listed automatically
      "models": { "qwen3-coder": { "limit": { "context": 131072, "output": 16384 } } }
    }
  },

  "permissions": [                                 // last match wins; only deny blocks
    { "action": "shell", "resource": "rm -rf *", "effect": "deny" },
    { "action": "read",  "resource": "*.pem",    "effect": "deny" }
  ],

  "agents": {
    "build": { "model": "anthropic/claude-opus-4-1" },         // override the main agent
    "docs": {                                                   // add a subagent
      "mode": "subagent",
      "description": "Writes and updates documentation",
      "system": "You write concise technical docs.",
      "permissions": [{ "action": "shell", "resource": "*", "effect": "deny" }]
    }
  },

  "mcp": {
    "servers": {
      "github": {
        "type": "local",
        "command": ["github-mcp-server", "stdio"],
        "environment": { "GITHUB_TOKEN": "{env:GITHUB_TOKEN}" }
      },
      "docs": { "type": "remote", "url": "https://mcp.example.com/mcp" }
    }
  },

  "hooks": {
    "BeforeTool":    [{ "matcher": "shell", "command": "./scripts/guard.sh" }],
    "TaskCompleted": [{ "command": "notify-send 'task done'", "timeout": 5000 }]
  },

  "workflow":   { "verify": ["bun test", "bun run typecheck"], "max_parallel": 3, "max_tasks": 40 },
  "goal":       { "auto_continue": false, "auto_complete": false },
  "compaction": { "auto": true, "keep": { "tokens": 15000 } },
  "experimental": { "subagent_depth": 3, "subagent_timeout": 3600000 },
  "compat":     { "claude": { "skills": true, "mcp": false } },
  "instructions": ["docs/CONVENTIONS.md"],
  "skills": ["./tools/skills"]
}
```

In this example you're setting up:

- `model` and `model_tiers`: the default model, and which models the names `fast`, `standard` and `strong` mean. `#high` selects a variant (reasoning effort) of the model.
- `providers.local-vllm`: a self-hosted OpenAI Chat Completions endpoint. No key is needed here; if one were, the wizard would store it in the credential store.
- `permissions`: two deny rules. Everything else runs without asking.
- `agents`: a stronger model for the main agent, and a new `docs` subagent that can't run shell commands.
- `mcp.servers`: one local stdio server and one remote server.
- `hooks`, `workflow`, `goal`, `compaction`: see the matching [Features](features.md#features) subsections.

The model IDs and the MCP URL are placeholders; the keys and shapes are real.

## Configuration reference

### Top-level keys (`plasma.json`)

| Key | Type | Default | Description |
|---|---|---|---|
| `model` | `"provider/model[#variant]"` or `{providerID, model, variant?}` | — | Default model. |
| `model_tiers` | `{fast?, standard?, strong?}`, each a model | session model | Models behind tier names. See [Providers and models](features.md#providers-and-models). |
| `default_agent` | string | `build` | Primary agent for new sessions. |
| `providers` | map of provider ID → provider | — | Provider overrides and custom providers. See [`providers.<id>`](#providersid). |
| `permissions` | list of `{action, resource, effect}` | `[]` | Global rules, appended to every agent's rules. See [Autonomy and permissions](features.md#autonomy-and-permissions). |
| `agents` | map of agent ID → agent | — | Built-in overrides and new agents. See [`agents.<id>`](#agentsid). |
| `commands` | map of name → `{template, description?, agent?, model?, subagent?}` | — | Prompt templates for the `/` list. |
| `harness` | `{enabled?, default?, providers?}` | disabled | Server-owned Codex and Claude Code CLI selection. Profiles and executables remain server-local. See [server-owned harnesses](harnesses.md). |
| `mcp` | `{timeout?: {startup, catalog, execution}, servers?: {…}}` | — | MCP servers. See [MCP servers](features.md#mcp-servers). |
| `hooks` | map of event → list of `{command, matcher?, timeout?}` | — | See [Lifecycle hooks](features.md#lifecycle-hooks). |
| `workflow.verify` | list of shell commands | `[]` | Gate commands for workflows (tests, typecheck, lint). |
| `workflow.max_parallel` | integer | `3` | Concurrent tasks per workflow run. |
| `workflow.max_tasks` | integer | `40` | Tasks per run, retries included. |
| `goal.auto_continue` | boolean | `true` | Send "keep going" prompts while a goal is active (at most 20); set to `false` to stop automatic prompting. |
| `goal.auto_complete` | boolean | `false` | Complete the goal as soon as every criterion is met, without waiting for a completion claim. |
| `compaction.auto` | boolean | `true` | Compact automatically near the context limit. |
| `compaction.keep.tokens` | integer | `15000` | Recent history kept verbatim after a compaction. |
| `compaction.buffer` | integer | 10% of the window | Tokens kept free before compaction triggers. |
| `experimental.subagent_depth` | integer | `3` | How deep subagents may nest. |
| `experimental.subagent_timeout` | ms | `3600000` | Wall-clock limit for a subagent. |
| `compat.claude.skills` | boolean | `false` | Load Claude Code skills, commands and enabled plugins. |
| `compat.claude.mcp` | boolean | `false` | Load MCP servers from Claude Code's config. |
| `skills` | list of paths or URLs | `[]` | Extra skill locations. |
| `instructions` | list of files or URLs | `[]` | Extra instruction files, added to `AGENTS.md`. |
| `references` | map of name → path, or `{repository, branch?, description?}` / `{path, description?}` | — | Outside directories and repositories the agent can use as context (and `@` in the prompt). |
| `shell` | string | system shell | Shell for the `shell` tool and the terminal pane. |
| `username` | string | — | Name shown in the transcript. |
| `snapshots` | boolean | `true` | Record step snapshots for undo. |
| `watcher.ignore` | list of globs | — | Paths the file watcher ignores. |
| `formatter` | `false` or map of name → `{command?, extensions?, environment?, disabled?}` | built-ins | Formatters run after edits. |
| `lsp` | `false` or map of name → `{command, extensions?, env?, initialization?, disabled?}` | built-ins | Language servers for diagnostics. |
| `tool_output` | `{max_lines?, max_bytes?}` | 2000 lines, 50 KB | When tool output is truncated in context (the full output is kept for 7 days). |
| `database` | `{retention_days?, keep_recent_runs?, size_warning_mb?}` | 30 days, 50 runs, 512 MiB | Retention for finished workflow runs. See [`database`](#database). |
| `media.image` | `{auto_resize?, max_width?, max_height?, max_base64_bytes?}` | — | Image attachment handling. |
| `websearch` | `false` or `{provider}` | — | Web search provider for the `websearch` tool. |
| `plugins` | list of package names or `{package, options?}` | — | Server plugins. Manage with `plasma plugin`. |
| `worktree.directory` | path | — | Parent directory for new git worktrees. |
| `warming` | boolean or `{prompt?, interval?, duration?}` | `false` | Keep-alive requests for recent sessions. |

### `database`

Finished workflow runs are history, not state. On startup and hourly, the server deletes `workflow_run` rows in `completed`, `failed` or `cancelled` state whose completion is older than `retention_days`, and their `workflow_step` rows go with them through the foreign key cascade. Queued, running, waiting and paused runs are never touched, and the newest `keep_recent_runs` runs are always kept even when they are older than the window. When the pass deletes anything it checkpoints and runs `VACUUM`, so the file shrinks instead of growing without bound.

When the database (including its WAL) is larger than `size_warning_mb` at startup, the server logs a warning with the size, the threshold and the retention policy. Set the keys in `plasma.json`:

| Key | Type | Default | Description |
|---|---|---|---|
| `retention_days` | integer | `30` | Age at which finished workflow runs are deleted. |
| `keep_recent_runs` | integer | `50` | Most recent runs never deleted, whatever their age. |
| `size_warning_mb` | integer | `512` | Database size that triggers the startup warning. |

### `providers.<id>`

| Field | Type | Description |
|---|---|---|
| `name` | string | Display name. |
| `package` | string | Transport. Custom providers use `@plasma/ai/providers/openai-compatible`, `…/openai-compatible-responses` or `…/anthropic-compatible`. |
| `settings.baseURL` | URL | Endpoint for a custom provider. |
| `settings.apiKey` | string | Accepted, but prefer the credential store. Use `{env:NAME}` if it must be in the file. |
| `settings.timeout` | ms or `false` | Total request timeout. |
| `settings.chunkTimeout` | ms | Fail a stream that sends nothing for this long (otherwise `PLASMA_STREAM_IDLE_TIMEOUT_MS`). |
| `settings.discover` | boolean | List the endpoint's models. On by default for localhost URLs. |
| `env` | list of variable names | Environment variables that hold the key. |
| `headers`, `body` | map | Extra request headers and body fields. |
| `models.<id>` | object | Per-model `name`, `limit {context, input, output}`, `capabilities`, `cost`, `variants`, `headers`, `body`, `disabled`. |

### `agents.<id>`

| Field | Type | Description |
|---|---|---|
| `mode` | `primary` \| `subagent` \| `all` | Where the agent can run. |
| `description` | string | When to use it. Subagent descriptions are shown to the model. |
| `system` | string | System prompt. |
| `model` | model reference | Model for this agent. |
| `permissions` | list of rules | Rules added after the global ones. |
| `steps` | integer | Maximum steps per prompt. |
| `timeout` | ms | Wall-clock limit (0 turns it off). |
| `hidden`, `disabled`, `color` | boolean, boolean, `#rrggbb` | Hide from pickers, remove, tint. |

Agents can also be Markdown files in `agent(s)/*.md` inside any config directory.

### MCP server entries

| Field | Local | Remote | Description |
|---|---|---|---|
| `type` | `"local"` | `"remote"` | Transport. |
| `command` | list | — | Command and arguments of a stdio server. |
| `cwd`, `environment` | yes | — | Working directory and extra environment. |
| `url`, `headers` | — | yes | Endpoint and headers. |
| `oauth` | — | `false` or `{client_id, client_secret, scope, callback_port, redirect_uri, auth_server_metadata_url}` | OAuth settings; run `plasma mcp auth <name>` to log in. |
| `disabled` | yes | yes | Keep the entry but don't start it. |
| `timeout` | yes | yes | Per-server timeout. |
| `codemode` | yes | yes | Default `true`. |

## TUI settings

`~/.config/plasma/cli.json` holds the terminal client's settings. The CLI owns the file and is its only writer; the Rust TUI reads it at startup and never writes it. `PLASMA_CLI_CONFIG_CONTENT` is laid over it. There is no settings page in v1: edit the file. The keys the Rust TUI honours:

| Key | Default | Description |
|---|---|---|
| `keybinds` | — | `{"<keybind id>": "key,key" \| "none"}`. The Rust TUI binds 15 ids; see [`docs/cheatsheet.md`](cheatsheet.md). `keybinds.leader` sets the first key of the reasoning toggle's sequence. |
| `theme.name` | — | Accepted and mapped to the one Console palette. Any old theme id loads without a warning. See [Theme and terminal tiers](features.md#theme-and-terminal-tiers). |
| `session.thinking` | `show` | `show` or `hide`: reasoning visibility the first time a session is shown. `ctrl+x t` toggles it per session. |
| `terminal.kitty_keyboard` | `true` | Request the Kitty keyboard protocol when the startup probe says the terminal supports it. |
| `terminal.title` | `true` | Update the window title (`plasma`, `plasma · input needed`). |

Keys written for the earlier TypeScript TUI (`tabs.*`, `diffs.*`, `mouse`, `animations`, `leader.timeout`, `scroll.*`, `cursor.*`, `prompt.*`, `attention.*`, …) still parse and are ignored. `session.verbosity`, `session.grouping`, `session.markdown` and `terminal.copy` are read but have no effect in v1. [`docs/settings.md`](settings.md) has the details, including the TUI's own `state.json` and its log.

## Environment variables

| Variable | Default | Purpose |
|---|---|---|
| `PLASMA_CONFIG_DIR` | `~/.config/plasma` | Global config directory. |
| `PLASMA_CONFIG` | — | Extra config file, above the global one. |
| `PLASMA_CONFIG_CONTENT` | — | Inline JSON config, highest precedence. |
| `PLASMA_CLI_CONFIG_CONTENT` | — | Inline JSON laid over `cli.json`. |
| `PLASMA_TUI_BIN` | — | Path to the `plasma-tui` binary to launch, instead of the one next to `plasma`. |
| `PLASMA_TUI_DEV` | off | `1` lets a source run use the workspace build (`target/release`, then `target/debug`). |
| `PLASMA_COLOR` | detected | TUI colour tier: `truecolor`, `256`, `16` or `mono`. |
| `NO_COLOR` | — | Any non-empty value: no colour in the TUI; bold and italic stay. |
| `PLASMA_GLYPHS` | detected | TUI glyph tier: `blocks` or `ascii`. |
| `PLASMA_EMOJI` | on | `off` or `0` replaces the role emoji with two-letter marks. |
| `PLASMA_HYPERLINKS` | detected | `on` or `off`: clickable OSC 8 links in the TUI. Off in Terminal.app, tmux, screen and the Linux console, where the full URL is shown instead. |
| `PLASMA_LOG_TRANSCRIPT` | off | `1` lets the TUI log transcript bodies (still redacted). |
| `PLASMA_DISABLE_PROJECT_CONFIG` | off | Ignore project config. |
| `PLASMA_DB` | `plasma-<channel>.db` | Database file name, or `:memory:`. |
| `PLASMA_PASSWORD` | random | Server password for `plasma serve` and `--server`. |
| `PLASMA_MODELS_FETCH` | off | Refresh the models.dev catalog from the network. Otherwise the bundled snapshot is used. |
| `PLASMA_MODELS_URL`, `PLASMA_MODELS_PATH` | — | Catalog URL (also turns fetching on), or a local catalog file. |
| `PLASMA_STREAM_IDLE_TIMEOUT_MS` | `600000` | Fail a model stream that sends nothing for this long. |
| `PLASMA_SNAPSHOT_RETENTION_DAYS` | `14` | How long undo snapshots are kept. |
| `PLASMA_LOG_LEVEL` | `INFO` | `DEBUG`, `INFO`, `WARN` or `ERROR`. |
| `PLASMA_DISABLE_FILEWATCHER` | off | Turn off the file watcher. |
| `OTEL_EXPORTER_OTLP_ENDPOINT`, `OTEL_EXPORTER_OTLP_HEADERS` | — | OpenTelemetry export. Nothing is exported unless set. |
| `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`, `XDG_CACHE_HOME` | standard | Roots for config, data, state and cache. |
| `INSTALL_INTERNAL_SKILLS` | — | Show skills marked internal in `plasma skills install`. |
| Provider variables (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `AWS_*`, `GOOGLE_VERTEX_*`, …) | — | Picked up by the matching provider, per the models.dev catalog. |

plasma sets these for child processes: `PLASMA_TERMINAL=1` in shells, and `PLASMA_HOOK_EVENT`, `PLASMA_PROJECT_DIR`, `PLASMA_SESSION_ID` for hook commands.

**Paths.** `plasma debug paths` prints them all.

| What | Default location |
|---|---|
| Config | `~/.config/plasma/`: `plasma.json(c)`, `cli.json`, `service-<channel>.json`, `workflows/`, `skills/` |
| Data | `~/.local/share/plasma/`: `plasma-<channel>.db`, `log/` (including the TUI's `tui.log`), `snapshot/`, `tool-output/`, `repos/` |
| State | `~/.local/state/plasma/`: service registration files, database locks and the TUI's `state.json` (mode 0600) |
| Scratch | `<tmpdir>/plasma-<uid>`, mode 0700 |
