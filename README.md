![supercode](docs/assets/banner.png)

# supercode

**supercode is a terminal coding agent that acts on its own: you give it a task, it plans, edits, runs and verifies, and you watch, steer or interrupt.**

> **TL;DR: what does supercode do?**
> You run `supercode` in a project. A terminal UI connects to a local background server, and the server runs the agent: it reads and edits files, runs shell commands, starts subagents and workflows, and never stops to ask for permission. Deny rules you write still block. Sessions, workflow runs and tasks are stored in a local SQLite database, so they survive Esc, restarts and crashes. You configure it with one JSON file, a settings page, or plain files in `.supercode/`, so a coding agent can set it up as easily as you can.

Made by Superaligned · Bun monorepo · TypeScript · macOS and Linux · `github.com/superaligned-to/supercode`

---

## Contents

- [Why supercode](#why-supercode)
- [Quickstart (5 minutes)](#quickstart-5-minutes)
- [Desktop GUI (Windows, macOS, Linux)](#desktop-gui-windows-macos-linux)
- [How it works](#how-it-works)
- [Concepts](#concepts)
- [Configuration](#configuration)
  - [Annotated example](#annotated-example)
  - [Configuration reference](#configuration-reference)
  - [Server-owned Codex and Claude harnesses](docs/harnesses.md)
  - [TUI settings](#tui-settings)
  - [Environment variables](#environment-variables)
- [Features](#features)
  - [Autonomy and permissions](#autonomy-and-permissions)
  - [Sessions](#sessions)
  - [Goals](#goals)
  - [Workflows](#workflows)
  - [Subagents, tasks, teams and mailbox](#subagents-tasks-teams-and-mailbox)
  - [Agents and tools](#agents-and-tools)
  - [Providers and models](#providers-and-models)
  - [Settings page](#settings-page)
  - [Skills and commands](#skills-and-commands)
  - [MCP servers](#mcp-servers)
  - [Lifecycle hooks](#lifecycle-hooks)
  - [Themes](#themes)
  - [The interface](#the-interface)
  - [Terminal notes](#terminal-notes)
- [Cheatsheet](#cheatsheet)
- [Screenshots](#screenshots)
- [For AI agents](#for-ai-agents)
- [CLI reference](#cli-reference)
- [FAQ and troubleshooting](#faq-and-troubleshooting)
- [Development](#development)
  - [Repository layout](#repository-layout)
- [Security](#security)

---

## Why supercode

A chat-style coding assistant works while the task is one edit. It stops working when:

- every file write and shell command waits for you to press "allow", so you can't leave it alone for ten minutes;
- a real task needs a plan, some exploration, an implementation, a test run and a review, and you end up driving each step by hand;
- a run dies when you close the terminal, hit Esc at the wrong moment, or the provider rate-limits you;
- you want a second agent on a side task, and there is no way to see what it's doing or talk to it;
- the tool is a hosted product, and your code, keys and history live on someone else's servers.

supercode is built around those problems:

| You get | What it means |
|---|---|
| **Always autonomous** | The agent never waits on a permission prompt. Every rule that would ask runs as allow; `deny` rules still block. |
| **Durable sessions** | Prompts, messages, tasks and workflow steps are rows in SQLite. Esc stops work cleanly, and a server restart resumes it. |
| **Code-first workflows** | Multi-step work is a small TypeScript file. The built-in **Ultra** plans, explores in parallel, implements, verifies with up to 3 repairs, reviews and checks acceptance. Say `ultracode` and the agent writes a workflow for the task itself, runs it in the background, and can save it as a reusable command. |
| **Goals with acceptance criteria** | `/goal <condition>` keeps a goal in the instructions; the agent records evidence against each criterion and completes it once all of them are met. |
| **Visible subagents** | Every subagent, workflow task and teammate is a task you can open, with a live agent tree above the prompt. |
| **Local and private** | One local server per channel. No account, no telemetry, no update checks. Only the providers you configure are contacted. |
| **Any model** | The models.dev catalog is bundled. Add any OpenAI Chat, OpenAI Responses or Anthropic compatible endpoint in a wizard; keys go to a credential store, not a config file. |
| **A TUI you can read** | One-line tool cells, a live status line, bottom-sheet pickers, a pipeline graph, a diff viewer, and 31 built-in themes. |

---

## Quickstart (5 minutes)

This walks you through installing supercode from the repository, connecting a model provider, and running your first task.

### Prerequisites

- [Bun](https://bun.sh) 1.4.2 or later (pinned in `package.json`)
- `git`
- An API key for a model provider (Anthropic, OpenAI, OpenRouter, …), or a local OpenAI-compatible server

### 1. Install

Clone the repository and run the installer:

```sh
git clone https://github.com/superaligned-to/supercode
cd supercode
./install.sh
```

`install.sh` runs `bun install --frozen-lockfile`, applies the native dependency fix, builds the `supercode` binary for your machine (`bun run build`), and links it to `~/.local/bin/supercode` (`bun run link`). If `~/.local/bin` is not on your `PATH`, it prints the line to add.

### 2. Start it in a project

```sh
cd ~/code/my-project
supercode
```

The first launch starts a background server, then opens the TUI. The home screen is only the prompt, with a status line under it:

```text
────────────────────────────────────────────────────────────
◆ add retry to the fetcher
────────────────────────────────────────────────────────────
<model> │ ~/code/my-project main                         ◆ auto
```

`◆ auto` on the right is a reminder that the agent acts without asking.

### 3. Connect a provider

Type `/connect` and press Enter. Pick a provider, paste its API key, and choose a model in the picker that follows. The key is saved in the credential store. You can change the model any time with `/models` or `ctrl+x m`.

To use a local or self-hosted endpoint instead, open `/settings`, go to the Providers tab, and add a custom provider (see [Providers and models](#providers-and-models)).

### 4. Send a prompt

Type a task and press Enter:

```text
add a --json flag to the export command and a test for it
```

The agent reads the code, edits files and runs commands. Each tool call is one line in the transcript (`• Wrote src/export.ts (+24 -3)`, `• Ran bun test · exit 0`). Press `escape` at any time to stop it. The session stays ready for your next prompt.

### 5. Run a workflow

For a bigger task, let the built-in Ultra workflow drive: open the command palette with `ctrl+p`, choose Workflow, pick `ultra`, and describe the task.

Ultra plans with a read-only planner, explores in parallel, implements, runs your verify commands, repairs up to 3 times, and reviews. Watch it in the agent tree above the prompt, or open the pipeline graph with `ctrl+x p`.

For a task that needs many agents, include `ultracode` in the prompt (or run `/ultracode` for the whole session) and the agent writes a workflow for it, starts it in the background, and reports back with one result. The Workflows entry in the command palette lists the runs; press `s` on the workflow page to save a run's script as a reusable workflow.

<details>
<summary>Next steps: verify commands, a goal, and a project config</summary>

Tell workflows how to check their work. Create `supercode.json` in the project root:

```json
{
  "workflow": { "verify": ["bun test", "bun run typecheck"] }
}
```

Then give the session a goal:

```text
/goal the export command supports --json
```

The agent records acceptance criteria and evidence with its `goal` tool; Ultra's last phase is an acceptance check. Once every criterion has met evidence, the agent ends its completion reply with `GOAL COMPLETE` and the harness completes the goal.

</details>

---

## Desktop GUI (Windows, macOS, Linux)

The desktop client lives in [`packages/gui`](packages/gui/README.md). Its [installation guide](packages/gui/README.md#install-the-prerequisites) covers platform prerequisites, dependency installation, development, and building/installing native Windows `.exe`, macOS `.app`/`.dmg`, and Linux packages.

After installing the prerequisites, run from this repository's root:

```sh
bun install --frozen-lockfile
bun run --cwd packages/gui tauri dev
```

For a Windows executable and installer:

```powershell
bun run --cwd packages/gui build:windows
Start-Process -FilePath .\packages\gui\target\release\supercode-gui.exe
```

Download the attached [desktop installers and packages](https://github.com/superaligned-to/supercode/releases/tag/gui-v2.0.19), or build from source above if your platform is not attached yet. To use the Supercode agent, start the local server separately with `bun run dev service start`, then use `/connect` or **Connect provider** in the GUI model picker. `/models` opens the full model list, including the Codex CLI catalog. See the [GUI README](packages/gui/README.md#status) for the current integration status. The TUI remains the reference interface.

---

## How it works

supercode is four layers. The TUI is only a client; the server owns every session.

```text
┌───────────────┐  client   ┌──────────────────┐        ┌───────────────────────────────────────┐
│ TUI           │ ────────▶ │ server           │ ─────▶ │ core runtime                          │
│ packages/tui  │  HTTP+SSE │ packages/server  │        │ packages/core                         │
│ renderer,     │ ◀──────── │ HttpApi from     │        │ sessions · runner · tools · agents ·  │
│ keymap, store │  events   │ packages/protocol│        │ workflows · tasks · MCP · providers   │
└───────────────┘           └──────────────────┘        └──────────────────┬────────────────────┘
                                                                           │ packages/ai
                                                                           ▼
                                   SQLite ~/.local/share/supercode/supercode-<channel>.db
```

- **TUI** (`packages/tui`) renders the transcript, prompt and pickers. It talks to the server only through `packages/client`, which is generated from `packages/protocol`.
- **Server** (`packages/server`) exposes a typed HTTP API with an event stream, and serves its schema at `/openapi.json`.
- **Core** (`packages/core`) holds sessions, the runner, agents, tools, permissions, workflows, tasks, the mailbox, MCP, providers and storage.
- **AI** (`packages/ai`) is the model transport layer: provider protocols, streaming, native compaction.

### The background service

`supercode` does not run the agent inside the TUI process. It finds or starts one local background server per channel:

1. It reads the registration file `~/.local/state/supercode/service-<channel>.json` (URL, PID, version, password; mode 0600).
2. If no healthy server is registered, it spawns `supercode serve --service`, which binds `127.0.0.1` on the channel's port (49376 for `stable`, 49377 for `local`).
3. If the registered server runs a different build, the client stops it and starts the new one. You see `◆ supercode · restarting background server (version mismatch)` on stderr.
4. The TUI connects with HTTP basic auth (user `supercode`, password from the service config).

Because sessions live in the server, closing the TUI does not stop a running agent, and several TUIs can attach to the same sessions. `--standalone` runs a private server that exits with the TUI instead. `supercode serve` runs only the server.

### A prompt, step by step

1. **Admit.** The TUI posts the prompt. Core writes it to a durable inbox row and wakes the session.
2. **Assemble.** The runner delivers inbox items, then builds the request: instructions (system, `AGENTS.md`, skills, goal), history since the last compaction checkpoint, and the tool list.
3. **Stream.** One model call per step. Stream events go on the bus; a projector turns them into message rows; the server forwards them to the TUI.
4. **Act.** Tool calls run inside the step. Permission checks allow everything except what a `deny` rule matches.
5. **Continue or settle.** The runner loops until the model stops calling tools, then the session goes idle. Near the context limit, compaction writes a checkpoint first.

Every step is snapshotted into a private git repository under the data directory, which is what `/undo` restores from. [`docs/architecture.md`](docs/architecture.md) has the ownership table for each subsystem.

---

## Concepts

| Term | Meaning |
|---|---|
| **Session** | One conversation with the agent, stored in SQLite. New IDs start with `sc_`. See [Sessions](#sessions). |
| **Location** | A project directory. Per-location services (tools, permissions, MCP, providers) are created once per directory. |
| **Service** | The background server a channel's TUIs share. See [The background service](#the-background-service). |
| **Channel** | `stable` for the installed binary, `local` for source runs. Each has its own database, server, port and log. |
| **Agent** | A system prompt, a model and permission rules. `build` (shown as "Supercode") is the primary agent; others run as subagents. |
| **Step** | One model call and the tool calls it makes. |
| **Tool** | Something the agent can do: `read`, `edit`, `shell`, `subagent`, `workflow`, … See [Agents and tools](#agents-and-tools). |
| **Permission rule** | `{action, resource, effect}`. `deny` blocks; `allow` and `ask` both run. |
| **Task** | A child session with a status: a subagent, a workflow task or a teammate. |
| **Workflow** | A TypeScript script the server runs step by step, journaling each step so it can resume. |
| **Run** | One execution of a workflow. One active or paused run per session. |
| **Ultra** | The built-in workflow: plan, explore, implement, verify, repair, review, acceptance. |
| **Goal** | A standing objective for a session, with acceptance criteria. The agent completes it once every criterion has met evidence; you set and delete it. |
| **Criterion** | One acceptance condition of a goal, with recorded evidence (`met` or `unmet`). |
| **Mailbox** | Durable messages between sessions. A message to an idle session arrives as a prompt. |
| **Team** | Named background teammates started with `team_spawn`, sharing a task list. |
| **Model tier** | `fast`, `standard` or `strong`: names that workflows and subagents use instead of a model ID. |
| **Variant** | A model's effort or thinking setting, written `provider/model#variant`. |
| **Compaction** | Summarizing older history into a checkpoint when the context fills up. |
| **Skill** | A `SKILL.md` folder of instructions the agent can load on demand. |
| **Command** | A Markdown prompt template that shows up in the `/` list. |
| **Hook** | A shell command run on a lifecycle event (before a tool, after a task, …). |
| **Leader key** | `ctrl+x`. A binding shown as `ctrl+x t` means press `ctrl+x`, release, then `t`. |

---

## Configuration

supercode reads two kinds of config:

| File | What it holds | Written by |
|---|---|---|
| `supercode.json` / `supercode.jsonc` | The runtime: models, providers, permissions, agents, MCP, hooks, workflows, goals. Read by the server. | You, the settings page (global file), `supercode mcp add` |
| `~/.config/supercode/cli.json` | The TUI: theme, keybinds, tabs, diffs, terminal behaviour. | You, the settings page |

Both files are JSONC (comments and trailing commas allowed) and reload live when they change.

**Where `supercode.json` is read from**, lowest to highest precedence (a later source wins key by key):

1. The global config directory `~/.config/supercode/` (or `SUPERCODE_CONFIG_DIR`): `supercode.json`, then `supercode.jsonc`.
2. The file named by `SUPERCODE_CONFIG`.
3. `supercode.json(c)` in every directory from the filesystem root down to the working directory, so the nearest one wins.
4. `.supercode/` directories in those same folders. Besides a `supercode.json(c)`, they hold `agent(s)/`, `command(s)/`, `workflows/`, `skill(s)/` and `themes/`.
5. Inline JSON in `SUPERCODE_CONFIG_CONTENT`.

Rules that apply everywhere:

- **Secrets stay out of the file.** Write `{env:NAME}` to read an environment variable, or `{file:path}` to inline a file (relative to the config file, `~` expanded). Better still, let `/connect` or the Providers tab put keys in the credential store.
- **Plural keys are canonical.** `providers`, `permissions`, `agents`, `commands`, `mcp.servers`, `plugins`. OpenCode's singular keys (`provider`, `permission`, `agent`, `command`, flat `mcp.<name>`) still load and are converted.
- **OpenCode config is not read.** `opencode.json`, `.opencode/supercode.json` and `~/.config/opencode` are ignored, so an installed `opencode` keeps its own setup. Only skills and commands under `.opencode/` and `~/.config/opencode/` load (see [Skills and commands](#skills-and-commands)). To carry a config over, copy it: `cp ~/.config/opencode/opencode.json ~/.config/supercode/supercode.json`.
- **See what loaded.** `supercode debug config` lists every config source in order.

### Annotated example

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
      "package": "@supercode/ai/providers/openai-compatible",
      "settings": { "baseURL": "http://localhost:8000/v1" },   // localhost: models are listed automatically
      "models": { "qwen3-coder": { "limit": { "context": 131072, "output": 16384 } } }
    }
  },

  "permissions": [                                 // last match wins; only deny blocks
    { "action": "shell", "resource": "rm -rf *", "effect": "deny" },
    { "action": "read",  "resource": "*.pem",    "effect": "deny" }
  ],

  "agents": {
    "review": { "model": "anthropic/claude-opus-4-1" },        // override a built-in agent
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
- `agents`: a stronger model for the built-in `review` agent, and a new `docs` subagent that can't run shell commands.
- `mcp.servers`: one local stdio server and one remote server.
- `hooks`, `workflow`, `goal`, `compaction`: see the matching [Features](#features) subsections.

The model IDs and the MCP URL are placeholders; the keys and shapes are real.

### Configuration reference

#### Top-level keys (`supercode.json`)

| Key | Type | Default | Description |
|---|---|---|---|
| `model` | `"provider/model[#variant]"` or `{providerID, model, variant?}` | — | Default model. |
| `model_tiers` | `{fast?, standard?, strong?}`, each a model | session model | Models behind tier names. See [Providers and models](#providers-and-models). |
| `default_agent` | string | `build` | Primary agent for new sessions. |
| `providers` | map of provider ID → provider | — | Provider overrides and custom providers. See [`providers.<id>`](#providersid). |
| `permissions` | list of `{action, resource, effect}` | `[]` | Global rules, appended to every agent's rules. See [Autonomy and permissions](#autonomy-and-permissions). |
| `agents` | map of agent ID → agent | — | Built-in overrides and new agents. See [`agents.<id>`](#agentsid). |
| `commands` | map of name → `{template, description?, agent?, model?, subagent?}` | — | Prompt templates for the `/` list. |
| `harness` | `{enabled?, default?, providers?}` | disabled | Server-owned Codex and Claude Code CLI selection. Profiles and executables remain server-local. See [server-owned harnesses](docs/harnesses.md). |
| `mcp` | `{timeout?: {startup, catalog, execution}, servers?: {…}}` | — | MCP servers. See [MCP servers](#mcp-servers). |
| `hooks` | map of event → list of `{command, matcher?, timeout?}` | — | See [Lifecycle hooks](#lifecycle-hooks). |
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
| `media.image` | `{auto_resize?, max_width?, max_height?, max_base64_bytes?}` | — | Image attachment handling. |
| `websearch` | `false` or `{provider}` | — | Web search provider for the `websearch` tool. |
| `plugins` | list of package names or `{package, options?}` | — | Server plugins. Manage with `supercode plugin`. |
| `worktree.directory` | path | — | Parent directory for new git worktrees. |
| `warming` | boolean or `{prompt?, interval?, duration?}` | `false` | Keep-alive requests for recent sessions. |

#### `providers.<id>`

| Field | Type | Description |
|---|---|---|
| `name` | string | Display name. |
| `package` | string | Transport. Custom providers use `@supercode/ai/providers/openai-compatible`, `…/openai-compatible-responses` or `…/anthropic-compatible`. |
| `settings.baseURL` | URL | Endpoint for a custom provider. |
| `settings.apiKey` | string | Accepted, but prefer the credential store. Use `{env:NAME}` if it must be in the file. |
| `settings.timeout` | ms or `false` | Total request timeout. |
| `settings.chunkTimeout` | ms | Fail a stream that sends nothing for this long (otherwise `SUPERCODE_STREAM_IDLE_TIMEOUT_MS`). |
| `settings.discover` | boolean | List the endpoint's models. On by default for localhost URLs. |
| `env` | list of variable names | Environment variables that hold the key. |
| `headers`, `body` | map | Extra request headers and body fields. |
| `models.<id>` | object | Per-model `name`, `limit {context, input, output}`, `capabilities`, `cost`, `variants`, `headers`, `body`, `disabled`. |

#### `agents.<id>`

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

#### MCP server entries

| Field | Local | Remote | Description |
|---|---|---|---|
| `type` | `"local"` | `"remote"` | Transport. |
| `command` | list | — | Command and arguments of a stdio server. |
| `cwd`, `environment` | yes | — | Working directory and extra environment. |
| `url`, `headers` | — | yes | Endpoint and headers. |
| `oauth` | — | `false` or `{client_id, client_secret, scope, callback_port, redirect_uri, auth_server_metadata_url}` | OAuth settings; run `supercode mcp auth <name>` to log in. |
| `disabled` | yes | yes | Keep the entry but don't start it. |
| `timeout` | yes | yes | Per-server timeout. |
| `codemode` | yes | yes | Default `true`. |

### TUI settings

`~/.config/supercode/cli.json` holds the TUI's settings. The settings page edits the same file. `SUPERCODE_CLI_CONFIG_CONTENT` is laid over it.

| Key | Default | Description |
|---|---|---|
| `theme.name` | `darkened` | Theme ID. See [Themes](#themes). |
| `keybinds` | — | `{"<keybind id>": "key,key" \| "none"}`. See [`docs/cheatsheet.md`](docs/cheatsheet.md) for every ID. `keybinds.leader` changes the leader. |
| `leader.timeout` | `2000` | Milliseconds to wait for the key after the leader. |
| `mouse` | `true` | Mouse capture. `false` hands selection back to the terminal. |
| `animations` | see note | Interface animations. |
| `scroll.speed`, `scroll.acceleration` | `3`, `false` | Transcript scrolling. |
| `cursor.style`, `cursor.blinking` | `block`, `true` | `block`, `underline`, `line` or `default`. |
| `session.verbosity` | `medium` | `low`, `medium` or `high`. `high` expands tool cells. |
| `session.thinking` | `hide` | Show or hide reasoning blocks. |
| `session.grouping` | `auto` | Group consecutive search and read calls into one cell. |
| `session.markdown` | `rendered` | `rendered` or `source`. |
| `session.tps` | `true` | Tokens per second in the status line while the model responds. |
| `session.scrollbar`, `session.image_preview` | `false` | Transcript scrollbar and inline images. |
| `session.new_location` | `launch` | New sessions start in the launch directory, or `inherit` the current one. |
| `tabs.mode` | `auto` | `auto`, `on` or `off`. `auto` turns tabs off when `HERDR_ENV=1`. |
| `tabs.scope` | `cwd` | Which sessions share a tab strip: the current directory or every session. |
| `diffs.view` | `auto` | `auto`, `split` or `unified`. |
| `diffs.source` | `branch` | What `/diff` shows first: `branch`, `committed`, `working` or `turn`. |
| `diffs.wrap`, `diffs.tree`, `diffs.single` | `word`, `true`, `false` | Line wrap, file tree, one file at a time. |
| `terminal.kitty_keyboard` | `true` | Request the Kitty keyboard protocol. |
| `terminal.title` | `true` | Update the window title. |
| `terminal.copy` | `select` | Copy on selection, or `manual`. |
| `prompt.paste` | `compact` | Collapse large pastes into a summary, or `full`. |
| `prompt.editor` | `true` | Send your editor's open file or selection as context. |
| `attention.notifications`, `attention.sound` | `false` | Desktop notifications and sounds when the agent finishes or fails. |

Note: the settings page lists Animations as off by default. Toggle it there or with the `app.toggle.animations` command.

### Environment variables

| Variable | Default | Purpose |
|---|---|---|
| `SUPERCODE_CONFIG_DIR` | `~/.config/supercode` | Global config directory. |
| `SUPERCODE_CONFIG` | — | Extra config file, above the global one. |
| `SUPERCODE_CONFIG_CONTENT` | — | Inline JSON config, highest precedence. |
| `SUPERCODE_CLI_CONFIG_CONTENT` | — | Inline JSON laid over `cli.json`. |
| `SUPERCODE_DISABLE_PROJECT_CONFIG` | off | Ignore project config. |
| `SUPERCODE_DB` | `supercode-<channel>.db` | Database file name, or `:memory:`. |
| `SUPERCODE_PASSWORD` | random | Server password for `supercode serve` and `--server`. |
| `SUPERCODE_MODELS_FETCH` | off | Refresh the models.dev catalog from the network. Otherwise the bundled snapshot is used. |
| `SUPERCODE_MODELS_URL`, `SUPERCODE_MODELS_PATH` | — | Catalog URL (also turns fetching on), or a local catalog file. |
| `SUPERCODE_STREAM_IDLE_TIMEOUT_MS` | `600000` | Fail a model stream that sends nothing for this long. |
| `SUPERCODE_SNAPSHOT_RETENTION_DAYS` | `14` | How long undo snapshots are kept. |
| `SUPERCODE_LOG_LEVEL` | `INFO` | `DEBUG`, `INFO`, `WARN` or `ERROR`. |
| `SUPERCODE_DISABLE_FILEWATCHER` | off | Turn off the file watcher. |
| `OTEL_EXPORTER_OTLP_ENDPOINT`, `OTEL_EXPORTER_OTLP_HEADERS` | — | OpenTelemetry export. Nothing is exported unless set. |
| `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`, `XDG_CACHE_HOME` | standard | Roots for config, data, state and cache. |
| `INSTALL_INTERNAL_SKILLS` | — | Show skills marked internal in `supercode skills install`. |
| Provider variables (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `AWS_*`, `GOOGLE_VERTEX_*`, …) | — | Picked up by the matching provider, per the models.dev catalog. |

supercode sets these for child processes: `SUPERCODE_TERMINAL=1` in shells, and `SUPERCODE_HOOK_EVENT`, `SUPERCODE_PROJECT_DIR`, `SUPERCODE_SESSION_ID` for hook commands.

**Paths.** `supercode debug paths` prints them all.

| What | Default location |
|---|---|
| Config | `~/.config/supercode/`: `supercode.json(c)`, `cli.json`, `service-<channel>.json`, `themes/`, `workflows/`, `skills/` |
| Data | `~/.local/share/supercode/`: `supercode-<channel>.db`, `log/`, `snapshot/`, `tool-output/`, `repos/` |
| State | `~/.local/state/supercode/`: service registration files and database locks |
| Scratch | `<tmpdir>/supercode-<uid>`, mode 0700 |

---

## Features

### Autonomy and permissions

The agent never waits for you. There is no approval mode, no plan mode and no build/plan toggle. When a tool call is checked:

1. The agent's rules are gathered in order: its built-in rules, then the global `permissions` from every config file, then the agent's own `permissions`.
2. The **last** matching rule wins. With no match the result is `ask`.
3. If the result is `deny`, the call fails and the model is told why. Anything else, `allow` or `ask`, runs.

So `deny` is the only effect that changes behaviour. That is also how read-only agents stay read-only: `explore`, `planner` and `review` deny everything and then allow a short list of reading tools.

```jsonc
{
  "permissions": [
    { "action": "shell", "resource": "git push*", "effect": "deny" },
    { "action": "edit",  "resource": "migrations/*", "effect": "deny" },
    { "action": "external_directory", "resource": "*", "effect": "deny" }
  ]
}
```

Actions include `read`, `edit`, `shell`, `grep`, `glob`, `webfetch`, `websearch`, `subagent`, `question`, `team`, `workflow` and `external_directory`. `resource` is a wildcard pattern: a path for file tools, the command line for `shell`.

The OpenCode shape still works and is converted: `"permission": {"shell": {"rm -rf*": "deny"}}`.

**Considerations**
- Global rules come after an agent's built-in rules. A global `allow` on `edit` would therefore undo the read-only agents' deny. Write global rules as denies.
- `supercode run` rejects a permission request that still resolves to ask (only a plugin's `permission.evaluate` hook can produce one) unless you pass `--auto`.
- The `◆ auto` marker in the status line is always there. An old `permission_mode` config key or `session.permissions` in `cli.json` is ignored.

### Sessions

A session is a conversation stored in the database. New session IDs start with `sc_`; older `ses_` IDs still load.

| Action | How |
|---|---|
| New session | `/new` or `ctrl+x n` |
| Switch sessions | `/sessions` (aliases `/resume`, `/continue`) or `ctrl+x l` |
| Continue from the shell | `supercode -c` (last session) or `supercode -s <id>` |
| Rename | `/rename [title]`; an empty title regenerates it |
| Fork | `/fork`: pick "Full session" or a message; history is copied up to before it |
| Compact | `/compact` or `ctrl+x c` |
| Undo / redo | `/undo` / `/redo`, or `ctrl+x u` / `ctrl+x r` |
| Side question | `/btw <question>` |
| Context breakdown | `/context` |
| Search | `/search` or `ctrl+x f`, then `f3` / `shift+f3` |
| Timeline | `/timeline` or `ctrl+x g`; `ctrl+x [` / `ctrl+x ]` jump between your prompts |
| Export | `/export` (Markdown or JSON), `supercode session export <id>` |

**Interrupting.** `ctrl+c` stops whatever is running: generation, a tool, a foreground subagent, a retry wait, a pending question. One press is enough; more presses are harmless. The session is left idle and ready. A running workflow pauses from its page (`ctrl+x p`, then `p`), or when one of its task sessions is interrupted.

**Steering and queueing.** `enter` while the agent works steers it: the prompt is delivered at the next safe step boundary. `ctrl+x enter` queues it until the current work ends. `ctrl+x shift+p` shows the queue.

**Tabs.** Open sessions show as tabs (`tabs.mode`, on by default). `ctrl+tab` / `ctrl+shift+tab` or `alt+↓` / `alt+↑` move between them, `ctrl+x 1`…`0` jump, `ctrl+x w` closes, `ctrl+shift+t` reopens.

**Compaction.** When the context nears the model's window (leaving `compaction.buffer` free, 10% by default), supercode writes a checkpoint: older history becomes a summary, or a provider-native compaction where the model supports one, and the last `compaction.keep.tokens` (15000) stay verbatim. Older rows stay in the database. A checkpoint that can't fit the window is refused rather than written.

**`/btw`.** Asks a one-shot side question with the session's context. It runs no tools and adds nothing to the parent conversation, and the running turn keeps going. The answer opens in a sheet; press `c` to copy it or `f` to fork the answer into a new session.

**`/context`.** Breaks the next request down by category: system, instructions, skills, conversation, tool results, compaction, tools, MCP and other.

**Undo.** `/undo` interrupts, restores files from the step snapshots, and puts your prompt back in the input. It never overwrites a file you edited after that turn; kept files are listed in the revert banner.

**Retry now.** When a provider error puts the session in a retry backoff, `ctrl+x shift+r` retries immediately.

**Long sessions.** The transcript loads recent history first and pages older messages in as you scroll.

### Goals

A goal is a standing objective that stays in the agent's instructions until it is completed, paused or cleared.

| Command | What it does |
|---|---|
| `/goal <condition>` | Set the goal and start working toward it |
| `/goal` | Ask for a condition, prefilled with the current one |
| `ctrl+x shift+g` | Delete the goal |

- The goal shows in the prompt footer (`◎ goal: <text>`) with how long it has been running; a paused goal reads `(paused)` and a completed one disappears.
- Acceptance criteria and completion belong to the agent's `goal` tool; the TUI only sets and deletes.
- Workflows record evidence against each criterion (`met` or `unmet`). Ultra's last phase is an acceptance check.
- The agent records met evidence for every criterion, then ends its completion reply with a line containing only `GOAL COMPLETE`; the harness completes the goal. The agent can also call `goal` with `complete` once every criterion is met. Goals without criteria cannot complete through either agent path. Set a new goal to reopen a completed one, or delete it.
- `goal.auto_continue` sends up to 20 "continue" prompts while the goal is active (on by default; set it to `false` to hand pacing back to you). A completion claim stops continuation even if evidence is missing, but only closes the goal when all criteria are met. Interruption, failure or exhausting the allowance pauses the goal.
- `goal.auto_complete: true` completes the goal as soon as every criterion is met, even without a completion claim.
- Goals belong to the top-level session, not to a subagent's session.

### Workflows

A workflow is a TypeScript script the server runs step by step. Every step is journaled with a fingerprint of its input, so a run survives Esc, restarts and failures.

Start a run from the command palette (`ctrl+p` → Workflow): pick a workflow, then describe the task. A run can be started without a task when the session has a goal. While a run exists, `ctrl+x p` opens the workflow page to pause, resume, retry, cancel or show it.

**Ultra.** The built-in workflow, "Plan, explore, implement, verify, review and fix a coding task, sized to the task":

| Phase | Agent · tier | What happens |
|---|---|---|
| Plan | `planner` · strong | Read-only plan: size, steps, what to explore, verify commands, criteria. |
| Explore | `explore` · fast | Up to 4 parallel read-only explorations. Skipped for small tasks. |
| Implement | `general` · strong | Makes the change. |
| Verify | shell | Runs `workflow.verify`. On failure, up to 3 repair tasks (`Repair 1/3` …); still failing fails the run. |
| Review | `review` · strong | Read-only review. Skipped for small tasks. |
| Fix | `general` | Runs only when the review has blocking findings. |
| Acceptance | `review` · standard | Checks each goal criterion and records evidence. Runs when the goal has criteria. |

Without `workflow.verify`, Ultra uses the planner's proposed commands, run through your shell permission rules.

**Controls.**
- `p` on the workflow page pauses a run. Ctrl+C inside a task's session interrupts that task, which pauses the run.
- `p` on the workflow page resumes a paused run: it replays finished steps from the journal and re-runs the interrupted one. After a server restart, running runs are marked paused; resume continues them.
- `r` on the workflow page re-runs a failed run from its failed step.
- One active or paused run per session.

**Pipeline graph.** `ctrl+x p` opens a full-page graph: each stage with its status and timing. `←` / `→` (or `h` / `l`) move between stages, `enter` drills into a stage's agents and then opens an agent's session, `p` pauses or resumes, `r` retries, `x` cancels, `escape` goes back.

**Writing a workflow.** Put a file in `.supercode/workflows/<name>.ts` (project) or `~/.config/supercode/workflows/<name>.ts` (global). Project files override global ones, which override built-ins, by name. Three forms are accepted:

```ts
// 1. workflow(name, fn): a global the loader provides; no import or export needed
workflow("fix-and-review", async (ctx) => {
  ctx.phase("Fix")
  const fix = await ctx.task({ title: "Fix tests", prompt: `Make the tests pass. ${ctx.input}` })
  const check = await ctx.verify({ commands: ctx.verifyCommands })
  if (!check.ok) return ctx.fail(check.checks.find((c) => !c.ok)?.output ?? "verification failed")
  const [review, docs] = await ctx.parallel([
    () => ctx.task({ title: "Review diff", prompt: "Review the change.", agent: "review", model: "strong" }),
    () => ctx.task({ title: "Check docs", prompt: "Do docs need updating?", agent: "planner", model: "fast" }),
  ])
  if (!(await ctx.approve({ title: "Ship it?", message: review.text }))) return ctx.fail("not approved")
  await ctx.message("owner", `Done: ${fix.text}`)
  return { review: review.text, docs: docs.text }
}, { description: "Fix failing tests, then review" })

// 2. export default async (ctx) => { … }        (optional: export const description = "…")
// 3. export default { description, inputRequired?, async run(ctx) { … } }
```

| `ctx` member | What it does |
|---|---|
| `input`, `goal`, `verifyCommands`, `run` | The task text, the session goal and criteria, `workflow.verify`, and the run's IDs. |
| `task({title, prompt, agent?, model?, json?, continue?, isolation?, timeout?, optional?, id?})` | Runs a child session as a task and returns `{status, text, data?, sessionID}`. `agent` defaults to `general`. `model` is a tier or `provider/model[#variant]`. `optional` returns failures instead of failing the run. `isolation: "worktree"` runs it in its own git worktree. |
| `parallel([...fns])` | Runs branches concurrently, at most `workflow.max_parallel` at a time. |
| `shell(cmd, opts?)` | Runs a command in the project and returns `{ok, code, output}`. Never throws. |
| `verify({commands, proposed?})` | Runs gate commands. `proposed: true` routes model-suggested commands through shell permissions. |
| `approve({title, message})` | Asks you; the run waits with status `waiting`. |
| `criterion({text, status, evidence})` | Records evidence against a goal criterion. |
| `message(to, text)` | Durable message to `"owner"` or a session ID. |
| `step(id, fn)` | Runs code once and replays its JSON result on resume. |
| `phase(title)`, `log(text)`, `fail(reason)` | Progress, logging, failing the run. |

Steps are keyed by `id`, or by position within their scope. A step whose input changed re-runs; a completed step with the same input replays. A run may start at most `workflow.max_tasks` tasks, retries included. [`docs/workflows.md`](docs/workflows.md) has the full guide.

### Subagents, tasks, teams and mailbox

Everything the agent starts is a **task**: a child session with a status (`pending`, `blocked`, `ready`, `running`, `waiting`, `completed`, `failed`, `cancelled`, `timed_out`).

- **Subagents.** The `subagent` tool runs a child session with another agent. With `background: true` it returns immediately and the parent hears back through the mailbox. `subagent_cancel` stops one. A parent interrupt cascades to foreground children. Subagents nest `experimental.subagent_depth` deep (default 3) and time out after `experimental.subagent_timeout` (default 1 hour).
- **Worktree isolation.** `isolation: "worktree"` (and, automatically, concurrent writing tasks in a workflow) runs a task in its own git worktree. A worktree with no changes is removed when the task ends; one with commits is kept on a `supercode/<task>` branch, and its path is reported. supercode never deletes a worktree that has changes.
- **Teams.** A team exists only when the agent creates one: `team_spawn` adds a named background teammate. Teammates share the `tasklist` tool and reach each other by name with `message`.
- **Mailbox.** Messages (`message`, `request`, `result`, `event`) are durable rows with a read time. A message to an idle session is delivered as a synthetic prompt.

**Seeing them.** The agent tree above the prompt shows running tasks nested by parent, each with a status glyph (○ pending, ◆ active, ✓ done, × failed), its activity, elapsed time and tokens. `ctrl+x o` focuses it; `enter` opens a task's session. The Tasks entry in the command palette (`ctrl+p`) opens a sheet of every task grouped as Workflow, Team and Subagents. Inside a child session, `↑` goes to the parent and `←` / `→` move between siblings.

### Agents and tools

| Agent | Mode | What it does |
|---|---|---|
| `build` ("Supercode") | primary | Runs tools autonomously; your deny rules still apply. |
| `general` | subagent | General work. Cannot ask questions, start subagents, teams or workflows. |
| `explore` | subagent | Read-only: `grep`, `glob`, `read`, `webfetch`, `websearch`. |
| `planner` | subagent | Read-only planning: `grep`, `glob`, `read`, and `git status/diff/log/show/ls-files/grep`. |
| `review` | subagent | Read-only review, same tools as `planner`. |
| `compaction`, `title`, `summary` | hidden | Internal: summaries and titles. |

Add or override agents under `agents` in config, or as Markdown files in `agent(s)/`. `@<agent>` in the prompt hands a prompt to a subagent. `supercode debug agents` lists what loaded.

| Tool | What it does |
|---|---|
| `read`, `write`, `edit`, `patch`, `glob`, `grep` | Files and search. |
| `shell` | Runs a command; can run it in the background. |
| `shell_job` | `list`, `status` or `kill` background shell jobs. |
| `webfetch`, `websearch` | Fetch a URL, search the web. |
| `question` | Ask you something (primary agent only). |
| `skill` | Load a skill's instructions. |
| `subagent`, `subagent_cancel` | Start or cancel a child session. |
| `workflow` | `list`, `start`, `status` or `cancel` workflows. |
| `goal` | `get`, `set`, `accept`, `pause`, `resume`, `clear`, record `evidence`, or `complete` when every criterion is met. |
| `tasklist` | Shared team task list: `list`, `create`, `claim`, `assign`, `complete`, `fail`, `cancel`, `wait`, `resume`. |
| `team_spawn` | Start a named background teammate. |
| `message` | `send` or `read` mailbox messages; `to` is a session ID, a teammate name, `lead` or `parent`. |
| `session_list`, `session_read` | List sessions, read a capped transcript of one in your own tree. |
| `session_rename`, `session_move` | Rename the session, move it to another worktree. |
| `models` | Search the model catalog. |
| `list_mcp_resources`, `read_mcp_resource` | MCP resources. MCP tools appear alongside these. |

### Providers and models

- **Catalog.** Providers and models come from a bundled models.dev snapshot. Nothing is fetched unless you set `SUPERCODE_MODELS_FETCH=1`.
- **Connect.** `/connect` (or `supercode auth login`) connects a provider or integration and then opens the model picker. `supercode auth list`, `auth switch` and `auth logout` manage saved accounts.
- **Custom providers.** Settings › Providers › add runs a wizard: API schema, base URL, API key, a connection test, the model list, then a name. The schemas are **OpenAI Chat Completions** (vLLM, llama.cpp, LM Studio, Ollama, LiteLLM), **OpenAI Responses** and **Anthropic Messages**. Leaving the key step empty keeps the stored key; `ctrl+d` clears it.
- **Credential store.** API keys entered through `/connect` or the wizard are stored in the `credential` table of the local database, never in a config file. A literal `apiKey` typed into the wizard is moved there; `{env:…}` and `{file:…}` references stay in the file.
- **Local models.** LM Studio, Ollama and vLLM are probed only when config names them (`"providers": {"ollama": {}}`). Any other OpenAI-compatible provider on localhost lists its models automatically.
- **Picking a model.** `/models` or `ctrl+x m` opens the picker (`ctrl+f` favorites, `ctrl+a` connects another provider). `f2` / `shift+f2` cycle recent models. `ctrl+t` or `/variants` changes the variant (reasoning effort).
- **Model tiers.** `model_tiers.fast`, `.standard` and `.strong` name models for workflows and subagents. Ultra explores on `fast` and plans, implements and reviews on `strong`. Unset tiers use the session model. Edit them on the Models settings tab.

### Settings page

`/settings` or `ctrl+x ,` opens a full page. It is the only settings surface: every row writes the same file you would edit by hand.

| Tab | What it edits | Written to |
|---|---|---|
| General | session, input, alerts, terminal and debug settings | `cli.json` |
| Appearance | theme, motion, tabs and diffs | `cli.json` |
| Models | default model and model tiers | global `supercode.json` |
| Providers | built-in and custom providers | global `supercode.json` plus the credential store |
| Agent | goal behaviour, compaction, subagent limits, Claude Code compatibility | global `supercode.json` |
| Workflows | verify commands, parallelism and task limits | global `supercode.json` |
| Hooks | shell hooks | global `supercode.json` |
| MCP | MCP servers | global `supercode.json` |
| Keys | every keybind, grouped | `keybinds` in `cli.json` |

- `←` / `→` switch tabs, `↑` / `↓` move between rows, `tab` / `shift+tab` between sections.
- `enter` or `space` changes a row: toggles flip, choices cycle or open a list, numbers and text open an input.
- Type anywhere to search every tab by label, description and keywords.
- A `●` after a value marks a setting that differs from its default.
- On the Keys tab, `enter` captures the next key press and `backspace` resets to the default.

TUI rows apply immediately; server rows go through the running server, which reloads its config. [`docs/settings.md`](docs/settings.md) has the details.

### Skills and commands

supercode reads [Agent Skills](https://agentskills.io) (`SKILL.md` with `name` and `description` frontmatter) from its own directories and from where other agents and [`npx skills`](https://github.com/vercel-labs/skills) install them.

| Scope | Locations, lowest to highest precedence | Default |
|---|---|---|
| global | Claude Code plugins and `~/.claude/skills` | off |
| global | `~/.config/opencode/skill(s)` | on |
| global | `~/.config/agents/skills`, `~/.agents/skills` | on |
| global | `~/.config/supercode/skill(s)`, `skills` paths in the global config | on |
| project | `<dir>/.claude/skills` | off |
| project | `<dir>/.opencode/skill(s)` | on |
| project | `<dir>/.agents/skills` | on |
| project | `<dir>/.supercode/skill(s)`, `skills` paths in project config | on |

A later skill with the same name replaces an earlier one, so project beats global and supercode's own directories beat other agents'. New skills are picked up without a restart. `metadata.supercode/autoinvoke: false` hides a skill from automatic use; `@<skill>` or `/skills` loads it by hand.

Commands (`command(s)/*.md` prompt templates) follow the same scope order, including OpenCode's `command(s)` directories.

```sh
supercode skills install vercel-labs/agent-skills --skill frontend-design   # into ./.agents/skills
supercode skills install owner/repo#v1 -g                                    # into ~/.agents/skills
supercode skills install ./my-skills -y                                      # every skill found
supercode skills list
supercode skills remove frontend-design [-g]
```

`install` (alias `add`) finds skills the way `npx skills add` does, never runs code from the source, and writes the same `skills-lock.json` / `~/.agents/.skill-lock.json` entries, so `npx skills list` and `update` keep working.

**Claude Code.** Claude Code skills, commands, enabled plugins and MCP servers load only when you turn them on under Settings › Agent › Claude Code (`"compat": {"claude": {"skills": true, "mcp": true}}`). supercode never writes Claude Code's files. See [`docs/skills.md`](docs/skills.md).

### MCP servers

Add servers under `mcp.servers` (see the [reference](#mcp-server-entries)), on the MCP settings tab, or from the shell:

```sh
supercode mcp add github -- github-mcp-server stdio           # local, into the project config
supercode mcp add docs --url https://mcp.example.com/mcp --global   # remote, into the global config
supercode mcp auth docs                                        # OAuth login for a remote server
supercode mcp list
```

- Servers from the global config run once per server process and are shared by every project; project servers run per project.
- stdio servers run in their own process group and retry a timed-out cold start.
- `ctrl+x shift+m` lists servers with their status; `space` enables or disables one and `ctrl+r` restarts it. A failed server shows on the home screen as `⊙ N MCP failed ctrl+x shift+m`.
- With `compat.claude.mcp`, servers from `~/.claude.json` and approved `.mcp.json` entries load too, read-only, marked `from Claude`.

### Lifecycle hooks

Hooks run a shell command on a lifecycle event:

```jsonc
{
  "hooks": {
    "BeforeTool":    [{ "matcher": "shell", "command": "./scripts/guard.sh" }],
    "TaskCompleted": [{ "command": "notify-send 'task done'" }]
  }
}
```

| Events | |
|---|---|
| Workflows | `WorkflowStart`, `WorkflowStop` |
| Tasks | `TaskCreated`, `TaskStarted`, `TaskCompleted`, `TaskFailed` |
| Tools | `BeforeTool`, `AfterTool`, `ToolFailed` |
| Model | `BeforeModel`, `AfterModel` |
| Compaction | `BeforeCompact`, `AfterCompact` |
| Idle | `AgentIdle` |

- The command gets the event as JSON on stdin, plus `SUPERCODE_HOOK_EVENT`, `SUPERCODE_PROJECT_DIR` and `SUPERCODE_SESSION_ID`.
- `matcher` is an exact name, names joined with `|`, or a regular expression.
- Exit 0 continues; stdout may be `{"decision": "block", "reason": "…"}` or add `context`. Exit 2 blocks, with stderr as the reason. Other exit codes are reported and ignored.
- `timeout` defaults to 30000 ms. A command that starts with `supercode ` runs this same binary.

### Themes

`darkened` is the default and `brightened` is its light counterpart. The built-in collection takes every color from each theme's upstream palette:

Ayu (Dark, Mirage, Light), Catppuccin (Mocha, Macchiato, Frappé, Latte), Dracula, Everforest (Dark, Light), GitHub (Dark, Light), Gruvbox (Dark, Light), Kanagawa Wave, Monokai, Night Owl, Nightfox, Nord, One Dark, One Light, Rosé Pine (Main, Moon, Dawn), Solarized (Dark, Light) and Tokyo Night (Night, Storm, Day).

Pick one with `/themes`, or Settings › Appearance › Theme: moving through the list previews each theme, `enter` keeps it, `escape` restores the old one. Or set `theme.name` in `cli.json` (`catppuccin-mocha`, `tokyo-night`, …). [`docs/themes.md`](docs/themes.md) lists every ID, its upstream source and the contrast checks.

**Custom themes.** Drop a JSON file in `themes/` under `~/.config/supercode/` or any `.supercode/`. The file name is the theme ID; a file with a built-in's name replaces it. The format is `{"base": {…tokens}, "dark": {"hue": {…}}, "light": {…}}`: `hue` defines color families (`gray`, `red`, … `accent`, `neutral`) with steps `100`–`900`, and tokens reference them (`"$hue.neutral.200"`). Copy `packages/tui/src/theme/assets/darkened.json` as a starting point. The older OpenCode theme format also loads.

### The interface

**Prompt.** A bare line between two rules, led by a `◆` caret. It grows up to a third of the terminal. After each turn a fast model suggests your next prompt as dimmed text in the empty input; `tab` accepts it, and typing, submitting or starting a turn dismisses it. Turn it off with Prompt suggestions in Settings › Agent.

| Prefix | What it does |
|---|---|
| `/` | Slash commands, custom commands and skills. Known commands are highlighted as you type; an unknown one is marked and the status line says `unknown command · sent as text`. |
| `@` | Attach a file (`@path#10-20` for lines), a skill, a reference, or hand off to an agent. |
| `!` in an empty prompt | Shell mode: the line runs as a shell command. `escape` leaves it. |

**Status line.** Under the prompt, segments separated by `│`:

| Segment | Example | Shown when |
|---|---|---|
| Model and variant | `claude-sonnet-4-5 high` | Always, except in shell mode |
| Context | `ctx ▰▰▱▱▱▱▱▱▱▱ 12% 15.3k/128k` | A session has usage |
| Tokens | `↑55k ↓30 ⟳40%` | Input (including cache), output (including reasoning), cache hit rate |
| Cost | `$0.42` | Non-zero |
| Location | `~/code/app main +24 -3` | Directory (clickable), git branch, working-tree diff |
| Speed | `87 tok/s` | While running (`session.tps`) |
| Agents | `2 agents` | Child sessions are running; click to open them |
| Goal | `◎ goal: <text>` | An active goal (right side); paused reads `(paused)`, completed is hidden |
| Mode | `◆ auto` | Always (right side) |

On narrow terminals the segments drop in this order: speed, cache rate, diff, cost, tokens, context bar, then the directory shortens.

**Live line.** While the agent works, one line above the prompt shows a pulsing glyph, the current activity, elapsed time, output tokens and `ctrl+c interrupt`. After Ctrl+C it reads `ctrl+c interrupting`.

**Tool cells.** Each tool call is one line: `• Ran bun test · exit 0`, `• Wrote src/export.ts (+24 -3)`. Failures show `×` and the first line of the error. Related searches and reads are grouped (`Searched a, b, c +2 · 12 hits`). Click a cell to expand it, or set `session.verbosity: "high"`.

**Bottom sheets.** Pickers (models, sessions, agents, themes, workflows, tasks) open full width at the bottom with a filter field. Type to fuzzy-filter; `enter` selects, `escape` closes. The footer lists the sheet's extra keys.

**Agent tree.** Above the prompt, running tasks nested by parent with status glyphs. Finished tasks fade after 30 seconds; more than 3 pending ones collapse into `○ N idle`. While a workflow runs, a one-line pipeline sits above the tree.

**Diff viewer.** `/diff` opens a full-page diff with a file tree. Sources: all changes on the branch (default), committed, uncommitted, and the last turn. `v` switches split and unified, `]` / `[` jump hunks, `n` / `p` jump files, `m` marks a file reviewed, `?` shows the rest.

**Exit.** `ctrl+d`, `ctrl+x q` or `/exit`. supercode prints the session title and `continue supercode -s <id>` so you can come back.

### Terminal notes

- **tmux escape-time.** tmux delays Esc by `escape-time` (500 ms by default). If it is over 50 ms, supercode shows a one-time warning. Add `set -sg escape-time 10` to `~/.tmux.conf` and reload tmux.
- **Newlines.** `enter` submits. `ctrl+j` and `alt+enter` always insert a newline; `shift+enter` and `ctrl+enter` do where the terminal reports them (Kitty keyboard protocol or xterm's modifyOtherKeys). Terminals that send a bare Enter for Shift+Enter (GNOME Terminal/VTE, Terminal.app, tmux without extended keys) submit instead; in tmux 3.2+ run `set -s extended-keys on`. Rebind with `input.submit` / `input.newline`.
- **Kitty keyboard protocol.** Requested by default. If a terminal accepts it but misreports keys, set `"terminal": {"kitty_keyboard": false}` or use Settings › General › Kitty keyboard. The change applies immediately.
- **Clipboard.** Locally, copies go to the system clipboard. Over SSH, or with no reachable clipboard, the TUI can only send OSC 52, which terminals never acknowledge. It says "Copied" only when the system clipboard was written or the terminal reported OSC 52 support; otherwise it warns. In tmux, forward OSC 52 with `set -g set-clipboard on`. In browser terminals that drop OSC 52, `"mouse": false` gives selection back to the terminal.

---

## Cheatsheet

The leader key is `ctrl+x`: `ctrl+x t` means press `ctrl+x`, release, then `t`. The full list of every default key and slash command, with keybind IDs for rebinding, is in [`docs/cheatsheet.md`](docs/cheatsheet.md).

### Leader key (`ctrl+x`)

| Keys | What it does |
|---|---|
| `ctrl+x ,` | Settings page |
| `ctrl+x s` | Status |
| `ctrl+x m` | Model picker |
| `ctrl+x a` | Agent picker |
| `ctrl+x shift+m` | MCP servers |
| `ctrl+x e` | Open the prompt in your external editor (`$EDITOR`) |
| `ctrl+x t` | Toggle the terminal pane |
| `ctrl+x ↓` / `ctrl+x ↑` | Select / close the terminal pane |
| `ctrl+x ←` / `ctrl+x →` | Focus the session pane / right pane |
| `ctrl+x i` | View image attachments |
| `ctrl+x shift+p` | Queued prompts |
| `ctrl+x shift+r` | Retry now, skipping a backoff |
| `ctrl+x n` / `ctrl+x l` | New session / session list |
| `ctrl+x w` | Close the current tab |
| `ctrl+x c` | Compact the session |
| `ctrl+x u` / `ctrl+x r` | Undo / redo the last prompt |
| `ctrl+x y` | Copy the last assistant message |
| `ctrl+x x` | Export the transcript |
| `ctrl+x f`, then `f3` / `shift+f3` | Search the transcript, step through matches |
| `ctrl+x g` | Timeline: jump to any prompt |
| `ctrl+x o` / `ctrl+x p` | Focus the agent tree / open the workflow graph |
| `ctrl+x 1`…`9` | Jump to a session tab (quick switch) |
| `ctrl+x [` / `ctrl+x ]` | Previous / next user message |
| `ctrl+x enter` | Queue the prompt instead of steering |

### Keys and commands

| Key or command | What it does |
|---|---|
| `enter` | Send the prompt (steers a running agent) |
| `shift+enter`, `alt+enter`, `ctrl+j` | Newline |
| `escape` | Back out: a dialog, page, shell mode or a child session |
| `ctrl+p` | Command palette |
| `f1` | Help |
| `f2` / `shift+f2` | Next / previous recently used model |
| `ctrl+t` | Cycle model variant |
| `ctrl+tab` / `ctrl+shift+tab` | Next / previous session tab |
| `!` in an empty prompt | Shell mode |
| `@file`, `@file#10-20`, `@agent`, `@skill` | Attach a file (or lines), hand off to a subagent, load a skill |
| `ctrl+p` → Workflow | Start a run; `ctrl+x p` opens the workflow page, where `p` pauses/resumes, `r` retries and `x` stops |
| `/goal <condition>` | Set a goal; `ctrl+x shift+g` deletes it |
| `/btw <question>` | Side question that stays out of the conversation |
| `ctrl+p` → Tasks | Open any subagent, workflow task or teammate |
| `/context` | What fills the context window |
| `/connect` · `/models` · `/themes` | Providers, models, themes |
| `/init` · `/review [commit\|branch\|pr]` | Guided `AGENTS.md` setup · review changes |
| `ctrl+c` | Interrupt the running agent; clear the idle prompt |
| `ctrl+d` or `/exit` | Exit |

---

## Screenshots

Taken from the real binary against a mock provider, in the default `darkened` theme unless a caption names another. `script/screenshots/take.sh` regenerates them.

| | |
|---|---|
| ![Home](docs/screenshots/home-dark.png) | ![Session](docs/screenshots/session-dark.png) |
| Home: only the prompt and the status line, with `◆ auto` on the right | A session: tabs, one-line tool cells and the full status line |
| ![Ultra result](docs/screenshots/workflow-inline.png) | ![Workflow graph](docs/screenshots/workflow-graph.png) |
| A finished Ultra run: its summary and the agent tree | `ctrl+x p`: the pipeline graph with timings |
| ![Slash commands](docs/screenshots/slash-popup.png) | ![Unknown command](docs/screenshots/unknown-command.png) |
| `/` lists commands with their descriptions | An unknown command is marked and sent as text |
| ![Settings](docs/screenshots/settings-general.png) | ![Appearance](docs/screenshots/settings-appearance.png) |
| `/settings`, General tab | Appearance tab: theme with live preview, motion, tabs, diffs |
| ![Model picker](docs/screenshots/model-picker.png) | ![Help](docs/screenshots/help.png) |
| The model picker beneath the transcript | The inline help sheet (`f1`) |
| ![Session picker](docs/screenshots/session-picker.png) | ![Delete confirmation](docs/screenshots/session-confirm.png) |
| Browse sessions in the inline picker | Confirm deletion in place with a second `ctrl+d` |
| ![/btw answer](docs/screenshots/btw-answer.png) | ![/btw fork](docs/screenshots/btw-fork.png) |
| Ask a side question without adding to the parent transcript | Fork its answer into a normal session with `f` |

Themes:

| | |
|---|---|
| ![Catppuccin Mocha](docs/screenshots/session-catppuccin-mocha.png) | ![Tokyo Night](docs/screenshots/session-tokyo-night.png) |
| `catppuccin-mocha` | `tokyo-night` |
| ![Gruvbox Dark](docs/screenshots/session-gruvbox-dark.png) | ![Rosé Pine Dawn](docs/screenshots/session-rose-pine-dawn.png) |
| `gruvbox-dark` | `rose-pine-dawn` |
| ![GitHub Light](docs/screenshots/session-github-light.png) | ![Brightened](docs/screenshots/session-brightened.png) |
| `github-light` | `brightened` |

---

## For AI agents

This section is written for coding agents that install, configure or change supercode. Humans can skip it.

### Where to read

| File | What it holds |
|---|---|
| `README.md` | This document: concepts, config reference, features, CLI. |
| `AGENTS.md` | The contract for agents changing this repository: dependency direction, style, tests, commits. |
| `docs/architecture.md` | Which package and service owns what; the session data flow. |
| `docs/workflows.md` | Workflows, tasks, mailbox, hooks. |
| `docs/cheatsheet.md` | Every keybind (with its ID) and slash command. |
| `docs/settings.md`, `docs/skills.md`, `docs/themes.md` | Settings page, skill locations, theme sources. |
| `docs/harnesses.md` | Server-owned Codex and Claude Code configuration, state, recovery, and real-CLI test lane. |
| `docs/upstream.md` | Upstream relationship and intentional divergences. |
| `packages/schema/src/config.ts` | The config schema itself. |
| `GET /openapi.json` | The live API schema of a running server (`supercode api` calls it). |

### Rules

- **Configure through files.** Runtime behaviour lives in `supercode.json(c)` (project, or `~/.config/supercode/`); TUI behaviour lives in `cli.json`. Both reload live. Use the plural keys (`providers`, `permissions`, `agents`, `mcp.servers`).
- **Never write a secret into a config file.** Use `{env:NAME}`, or have the user run `/connect` so the key lands in the credential store.
- **Restrict with deny rules.** There is no approval mode to lean on. If something must not happen, add a `deny` rule; don't add global `allow` rules, which can undo read-only agents.
- **Verify what loaded.** `supercode debug config`, `supercode debug agents`, `supercode debug paths` and `supercode mcp list` show the effective state.
- **Don't touch `opencode` files.** supercode doesn't read `opencode.json`; never write one for it.

### Recipes

**Run a task headless and parse the result**

```sh
supercode run --format json -m anthropic/claude-sonnet-4-5 "add a --json flag to export"
```

`--format json` prints one JSON object per line with a `type` of `step_start`, `text`, `reasoning`, `tool_use`, `step_finish` or `error`. Add `-c` or `-s <id>` to continue a session, `-f <file>` to attach files.

**Add a verify gate and run Ultra**

1. Write `{"workflow": {"verify": ["bun test"]}}` to the project's `supercode.json`.
2. Start `ultra` from the command palette (`ctrl+p` → Workflow) and describe the task. From inside a session, the agent can start the same run with the `workflow` tool (`action: "start"`).

**Add a project workflow**

1. Create `.supercode/workflows/<name>.ts` with `workflow("<name>", async (ctx) => { … })`.
2. It appears in the palette's Workflow list immediately; pick it and describe the task.

**Add an MCP server**

```sh
supercode mcp add <name> -- <command> <args…>       # or --url <url> for a remote server
supercode mcp list
```

**Change a keybind**

Merge `{"keybinds": {"<id>": "<key>"}}` into `~/.config/supercode/cli.json`. The IDs are in `docs/cheatsheet.md`; `"none"` unbinds.

### Conventions for changing this repository

From [`AGENTS.md`](AGENTS.md):

- Dependencies point from `schema` to `core` and `protocol`, then to `server`. `client` depends only on `schema` and `protocol`; the TUI reaches the server only through `client`.
- After changing the protocol or the server `HttpApi`, run `bun run generate` in `packages/client`. Never edit generated client files.
- Never add runtime calls to hosted OpenCode services; provider integrations run only when the user configures them.
- Tests run per package (`cd packages/core && bun run test`), never from the root. `bun run check` is the full lint and typecheck.
- Branches are at most three hyphenated words, no prefixes. Commits and PR titles are `type(scope): summary`.
- Choose TUI theme tokens by semantic role, never by their current color.

---

## CLI reference

```text
supercode [directory] [-c] [-s <id>] [--prompt <text>] [--standalone | --server <url>] [--print-logs]
```

| Flag | Description |
|---|---|
| `directory` | Project to open (default: the current directory). |
| `-c`, `--continue` | Continue the last session. |
| `-s`, `--session <id>` | Continue a specific session. |
| `--prompt <text>` | Start with this prompt. |
| `--standalone` | Run a private server that exits with the TUI, instead of the background service. |
| `--server <url>` | Connect to a server at this URL (uses `SUPERCODE_PASSWORD`). |
| `--print-logs` | Print logs to stderr (server logs need `--standalone`). |
| `--auto` | Accepted for compatibility; the TUI is always autonomous. |
| `--help`, `--version` | Help, and the build version (`<version>+<commit>`). |

"Server flags" below means `--standalone` and `--server <url>`.

| Subcommand | Description |
|---|---|
| `supercode run [message…]` | Headless run. Flags: `-c`, `-s <id>`, `--fork`, `-m provider/model[#variant]`, `--agent`, `--format default\|json`, `-f <file>` (repeatable), `--title`, `--thinking`, `--auto`, server flags. |
| `supercode serve` | API server only. `--hostname` (default `127.0.0.1`), `--port` (default random), `--cors <origin>`, `--service`, `--stdio`. |
| `supercode service start\|stop\|restart\|status` | Manage the background server. |
| `supercode service get [key]`, `set <key> <value>`, `unset <key>` | Service config: `hostname`, `port`, `password`, `cors`, `env`. `set`/`unset` stop the service first. |
| `supercode models` | List available models. |
| `supercode auth list\|login\|logout\|switch` | Manage provider and integration accounts. `login [target] [--method] [--answer k=v]`. |
| `supercode mcp list\|add\|auth\|logout` | Manage MCP servers. `add <name> [-- command…] [--url] [--header k=v] [--env k=v] [--global]`. |
| `supercode skills install\|list\|remove` | Aliases `add`, `ls`, `rm`. `install <source> [-g] [-s name…] [-y] [--force]`. |
| `supercode plugin list\|add\|check\|update\|remove` | Manage server plugins. |
| `supercode session list [-n N] [--format table\|json]` | Top-level sessions in this project, newest first. |
| `supercode session rename <id> <title>` | Rename a session. |
| `supercode session delete <id>` | Delete a session and its children. |
| `supercode session prune --older-than <days> [--archived] [--dry-run]` | Delete old sessions across all projects. |
| `supercode session export [id] [--sanitize]`, `session import <file\|url> [--directory]` | Export or import a session as JSON. |
| `supercode db vacuum` | Reclaim database space. Stop the service and close every TUI first. |
| `supercode reload` | Reload configuration on the running server. |
| `supercode api <operationId \| METHOD path>` | Call the running server. `-d <body>`, `-H name:value`, `--param k=v`. |
| `supercode debug agents\|config\|paths [name]` | Show loaded agents, config sources, or global paths. |

---

## FAQ and troubleshooting

**Does it ever ask before running a command?**
No. Rules that would ask run as allow. Add `deny` rules for anything that must never happen (see [Autonomy and permissions](#autonomy-and-permissions)).

**Esc doesn't stop the agent right away inside tmux.**
tmux holds Esc for `escape-time` milliseconds. Set `set -sg escape-time 10` in `~/.tmux.conf` and reload tmux.

**Shift+Enter sends the prompt instead of adding a line.**
Your terminal sends a bare Enter. Use `ctrl+j` or `alt+enter`, or in tmux 3.2+ run `set -s extended-keys on`. See [Terminal notes](#terminal-notes).

**"Copied" never appears over SSH.**
The TUI can only send OSC 52 there, and says "Copied" only when it knows it worked. In tmux, `set -g set-clipboard on`.

**The background server fails to start: port in use.**
Another process holds the channel's port (49376 for the installed binary). Pick another with `supercode service set port <port>`, or run `supercode --standalone`.

**I rebuilt, but the old version is still running.**
Every build has its own version (`0.1.0+<commit>`). The next `supercode` launch replaces a server running a different build. To force it, `supercode service restart`.

**A second `supercode serve` fails with a database lock error.**
One server owns a data directory at a time. Use the running service, or point the second one at other data (`SUPERCODE_DB`, or `XDG_DATA_HOME`).

**Can I work on supercode with supercode?**
Yes. The installed binary uses channel `stable`; `bun run dev` uses `local`. They keep separate databases, servers and ports.

**My OpenCode config isn't picked up.**
supercode doesn't read `opencode.json` or `~/.config/opencode`. Copy it to `~/.config/supercode/supercode.json`. Skills and commands under `.opencode/` do load.

**A workflow stopped after a restart.**
Runs that were running when the server stopped are marked paused. `p` on the workflow page resumes from the journal.

**Ultra's verify step keeps failing.**
It stops after 3 repairs. Check `workflow.verify` (Settings › Workflows) and run the commands yourself. Without verify commands, Ultra uses the planner's suggestions.

**The model list is out of date.**
The catalog is a bundled snapshot. Set `SUPERCODE_MODELS_FETCH=1` to refresh it from models.dev, or add the model under `providers.<id>.models`.

**An MCP server shows as failed.**
`ctrl+x shift+m` shows the error; `ctrl+r` restarts it. `supercode mcp list` shows status from the shell.

**The database is large.**
`supercode session prune --older-than 30` deletes old sessions; then stop the service and run `supercode db vacuum`. Undo snapshots are pruned after 14 days on their own.

**Where are the logs?**
`~/.local/share/supercode/log/supercode.log` (`supercode-local.log` for source runs). `supercode --standalone --print-logs` prints them to stderr.

---

## Development

supercode is a lean fork of [OpenCode v2](https://github.com/anomalyco/opencode): the runtime, local server and TUI, with upstream's desktop and web apps, hosted services and distribution removed. The TUI is the reference client; `packages/gui` is the supported Supercode desktop client, with provenance recorded in [`packages/gui/UPSTREAM.md`](packages/gui/UPSTREAM.md). [`docs/upstream.md`](docs/upstream.md) lists what changed and how upstream changes are brought in.

```sh
bun install --frozen-lockfile
bun run fix:dependencies
bun run dev                        # CLI + TUI from source (channel local)
bun run dev:vite                   # TUI with hot reload
bun run build                      # build packages/cli/dist/supercode
bun run link / bun run unlink      # manage ~/.local/bin/supercode
bun run check                      # full repository gate
cd packages/core && bun run test   # tests run per package, never from the root
```

- `script/smoke/tui-smoke.sh` and `script/smoke/workflow-smoke.sh` (with `SUPERCODE_BIN=packages/cli/dist/supercode`) drive the real binary in tmux against a mock provider (`script/smoke/mock-openai.ts`).
- `script/screenshots/take.sh` captures the screenshots above the same way.
- Benchmarks and their baselines are in [`docs/benchmarks.md`](docs/benchmarks.md); issues tracked for this project are in [`docs/issues.md`](docs/issues.md).
- `.github/workflows/release.yml` can attach `darwin-arm64` and `linux-x64` builds to a tagged release. The repository and `./install.sh` remain the main way to install.

### Repository layout

| Path | What it is |
|---|---|
| `packages/cli` | The `supercode` binary: command parsing, service discovery, headless `run`, build script |
| `packages/tui` | The terminal UI: routes, prompt, keymap, settings page, themes, feature plugins |
| `packages/client` | Typed client generated from the protocol; service discovery and the TUI state store |
| `packages/server` | HTTP API server with event streaming |
| `packages/protocol` | The API contract shared by server and client |
| `packages/core` | Runtime: sessions, runner, agents, tools, permissions, workflows, tasks, mailbox, MCP, providers, storage |
| `packages/ai` | Model transports and provider protocols |
| `packages/schema` | Shared schemas, including the config schema |
| `packages/plugin` | Plugin API for server and TUI plugins |
| `packages/theme` | Theme schema and resolution |
| `packages/codemode` | Confined code execution over schema-described tools (MCP codemode) |
| `packages/merman`, `packages/latex` | Terminal rendering of Mermaid diagrams and LaTeX math in Markdown |
| `packages/util` | Shared utilities: paths, logging, processes |
| `packages/http-recorder`, `packages/simulation` | Test support: recorded HTTP cassettes, simulated sessions |
| `packages/httpapi-codegen`, `packages/script` | Client code generation and build helpers |
| `script/` | Smoke tests, screenshots, rename tooling, lint rules |
| `docs/` | Architecture, workflows, settings, skills, themes, cheatsheet, upstream |
| `.supercode/` | This repository's own supercode config and skills |

---

## Security

- supercode runs commands and edits files without asking. Run it where that is acceptable, and write `deny` rules for what must never happen.
- The background server binds `127.0.0.1` and requires HTTP basic auth. Its password and registration are stored in files with mode 0600. If you bind `serve` to another interface with `--hostname`, set `SUPERCODE_PASSWORD` and treat the port as a remote shell.
- API keys from `/connect` and the provider wizard are stored in the local SQLite database under `~/.local/share/supercode`, not in config files. Protect that directory like any other credential file.
- The agent's scratch directory is `<tmpdir>/supercode-<uid>` with mode 0700.
- No telemetry and no update checks. The model catalog is fetched only with `SUPERCODE_MODELS_FETCH`, and OTLP export happens only with `OTEL_EXPORTER_OTLP_ENDPOINT`. Only the providers and MCP servers you configure are contacted.
- `supercode skills install` never runs code from the source and skips symlinks that point outside it.
