![plasma, the harness that builds itself](docs/assets/banner.jpg)

# plasma

**plasma is a terminal coding agent whose harness is meant to build itself.** Today it plans, edits, runs and verifies on its own while you watch, steer or interrupt. The next layer, cells, lets it learn from each session and write the small modules that change how it works.

> **TL;DR: what does plasma do?**
> You run `plasma` in a project. A terminal UI (a Rust client) connects to a local background server, and the server runs the agent: it reads and edits files, runs shell commands, starts subagents and workflows, and never stops to ask for permission. Deny rules you write still block. Sessions, workflow runs and tasks are stored in a local SQLite database, so they survive Esc, restarts and crashes. You configure it with JSON files and plain files in `.plasma/`, so a coding agent can set it up as easily as you can.
>
> Cells are designed and not built yet. [The harness that builds itself](#the-harness-that-builds-itself) describes the plan and marks what exists today.

Made by Superaligned · Bun monorepo · TypeScript server, Rust TUI · macOS and Linux (glibc or musl), x64 and arm64 · `github.com/superaligned-to/plasma`

---

## Contents

- [Why plasma](#why-plasma)
- [The harness that builds itself](#the-harness-that-builds-itself)
- [Quickstart (5 minutes)](#quickstart-5-minutes)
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
  - [Skills and commands](#skills-and-commands)
  - [MCP servers](#mcp-servers)
  - [Lifecycle hooks](#lifecycle-hooks)
  - [Theme and terminal tiers](#theme-and-terminal-tiers)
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

## Why plasma

A chat-style coding assistant works while the task is one edit. It stops working when:

- every file write and shell command waits for you to press "allow", so you can't leave it alone for ten minutes;
- a real task needs a plan, some exploration, an implementation, a test run and a review, and you end up driving each step by hand;
- a run dies when you close the terminal, hit Esc at the wrong moment, or the provider rate-limits you;
- you want a second agent on a side task, and there is no way to see what it's doing or talk to it;
- the tool is a hosted product, and your code, keys and history live on someone else's servers.

plasma is built around those problems:

| You get | What it means |
|---|---|
| **Always autonomous** | The agent never waits on a permission prompt. Every rule that would ask runs as allow; `deny` rules still block. |
| **Durable sessions** | Prompts, messages, tasks and workflow steps are rows in SQLite. `ctrl+c` stops work cleanly, and a server restart resumes it. |
| **Code-first workflows** | Multi-step work is a small TypeScript file. The built-in **Ultra** plans, explores in parallel, implements, verifies with up to 3 repairs, reviews and checks acceptance. Say `ultracode` and the agent writes a workflow for the task itself, runs it in the background, and can save it as a reusable command. |
| **Goals with acceptance criteria** | A goal stays in the instructions; the agent records evidence against each criterion with its `goal` tool and completes the goal once all of them are met. |
| **Visible subagents** | Every subagent, workflow task and teammate is a task you can open: `ctrl+a` lists the children of a session, and a workflow run has a live line and a drill-down progress view. |
| **Local and private** | One local server per channel. No account, no telemetry, no update checks. Only the providers you configure are contacted. |
| **Any model** | The models.dev catalog is bundled. Add any OpenAI Chat, OpenAI Responses or Anthropic compatible endpoint under `providers`; `plasma auth login` puts keys in a credential store, not a config file. |
| **A TUI you can read** | A Rust client with an inline viewport: finished output goes to your terminal's own scrollback, so scrolling, search and copy are native. One status line, one workflow line, filterable overlays, and colour that only means state. |

---

## The harness that builds itself

Status: design. Nothing in this section ships yet. The plan waits for the server core to move to Rust, and the first slice loads one cell file with one tool, hot reload, an action journal and a `/cells` list. Everything above and below this section describes what plasma does today.

A coding harness is a pile of decisions: what stays in context, which model runs a step, which tool calls go through, when to stop, what to show. Today those decisions are fixed in code or in config you write by hand. The plan turns them into **cells**: small durable modules that the harness loads, runs and retires while you work, and that it writes for itself when it notices a repeated cost.

### Cells

A cell is one file in `.plasma/cells/`, written like a game-engine component. It implements the `onX` methods it cares about (`onToolCall`, `onStepStart`, `onToolResult`, `onSessionEnded` and dozens more) and the cell runtime calls them. Through its `ctx` a cell reaches the whole harness: sessions, models, agents, tools, files, shell, HTTP, MCP, the UI, its own memory and other cells. It can add tools (seen by the model as `<cell>__<tool>`), block or rewrite tool calls, prune context, route a step to another model, steer or stop a session, spawn agents and draw views in the TUI.

```js
// .plasma/cells/stuck-detector.js (planned API)
export default cell({
  id: "stuck-detector",
  can: ["session"],
  onToolError({ call }, ctx) {
    const n = ctx.state.update(`fail:${call.tool}:${JSON.stringify(call.args)}`, (n = 0) => n + 1)
    if (n === 3) ctx.session.say("That call failed 3 times. Try a different approach.")
  },
})
```

Cells are trusted code, so they get no permission prompts. Every action a cell takes is recorded as a session event with the cell's id and revision, so replay and revert of a session match what happened.

### The meta cell writes the cells

The working agent does the task and spends no tokens on cells. A core **meta cell** watches every session with plain rules first (the same tool failed three times, the same file read three times unchanged, tool output over 30 KB three times, a correction from you) and calls its own model only when a rule trips, plus once at session end. It writes, fixes and retires cells. You write cells only through `/cell new`, `/cell edit` and `/cell rm`, and inspect them in `/cells`.

An illustrative session that starts with no cells and ends with three:

```
00:03  · shell  bun test                   41 KB output, 1 fail
00:09  ◆ rule tripped: big-output          3× shell output over 30 KB
00:10  ◆ writes log-shrink rev 1           onToolResult          trust: session
00:12  ▸ log-shrink                        40 KB → 1.2 KB
00:17  ◆ rule tripped: repeat-read         src/auth/session.ts read 3× unchanged
00:18  ◆ writes dedupe-reads rev 1         onContext             trust: shadow
00:21  you: "don't run the whole suite, just the auth package"
00:22  ◆ writes scoped-tests rev 1         onToolCall → rewrite  trust: session
00:23  ▸ scoped-tests                      bun test --workspace → bun test packages/auth
00:31  ◆ session-end review                log-shrink saved ~190k tokens, dedupe-reads replays 4/4
00:33  prompt box: This session made 3 cells. Keep them for this project?
```

The next session in the project starts with those cells loaded, and the first whole-suite test run is rewritten without anyone repeating the instruction.

### Trust, keeping and dying

A new cell climbs a ladder: **shadow** (its decisions are logged and never applied), **session** (live until the session ends), **project**, then **user or team**. A cell that intercepts or replaces a decision starts in shadow. Every step past session scope is your call; a passing replay against recorded sessions is shown as evidence and never promotes a cell on its own.

When you exit with undecided cells, the prompt box asks: keep all, pick, drop all, or later. Later, or a hard quit, parks them: they load nowhere, the next session in the project asks again, and a parked cell is deleted after 7 days. A permanent cell dies when you remove it, when a better cell replaces it, when it keeps failing (disabled first, deleted if not fixed), or after 30 days unused (plasma asks first). Deletion removes the code and keeps a tombstone with the id, revision, code fingerprint and reason, so old journal entries stay readable.

### What exists today

plasma's plugin system already covers most of the surfaces cells need: transforms for agents, commands, MCP servers, models, providers, skills and tools, and runtime hooks for session context, retries, model requests and tool execution, on top of an in-memory event bus. The cell loader, `ctx`, the meta cell, the `/cell` commands and the `/cells` view do not exist yet.

---

## Quickstart (5 minutes)

This walks you through installing plasma from the repository, connecting a model provider, and running your first task.

### Prerequisites

- [Bun](https://bun.sh) exactly 1.4.2, the version pinned in `package.json`; the installer stops on any other version
- Rust and `cargo` from [rustup](https://rustup.rs). `rust-toolchain.toml` pins the toolchain (1.93.1) and rustup installs it on the first build.
- `git`
- An API key for a model provider (Anthropic, OpenAI, OpenRouter, …), or a local OpenAI-compatible server

### 1. Install

Clone the repository and run the installer:

```sh
git clone https://github.com/superaligned-to/plasma
cd plasma
./install.sh
```

`install.sh` runs `bun install --frozen-lockfile` and applies the native dependency fix. `bun run build` then builds two binaries for your machine: `packages/cli/dist/plasma` (the CLI and server) and `packages/cli/dist/plasma-tui` next to it (the Rust terminal client, `cargo build --release -p plasma-tui`). Last, `bun run link` links `plasma` and `plasma-tui` into `~/.local/bin` (or `$PLASMA_BIN_DIR`). If that directory is not on your `PATH`, it prints the line to add.

| System | Command |
| --- | --- |
| macOS arm64 or x64 | `./install.sh` |
| Linux x64 or arm64, glibc or musl (Alpine needs `build-base libgcc libstdc++`) | `./install.sh` |
| Windows x64 (PowerShell, MSVC Build Tools for `cargo`) | `powershell -ExecutionPolicy Bypass -File install.ps1` |

On Windows, `install.ps1` builds `plasma.exe` and `plasma-tui.exe`, writes `plasma.cmd` and `plasma-tui.cmd` shims into `%USERPROFILE%\.local\bin` and adds that directory to your user `PATH`. From Git Bash or MSYS, run `install.ps1` too; `install.sh` refuses those shells.

Running the installer again rebuilds and replaces an older `plasma` link or shim. It refuses to overwrite a file it did not write. To uninstall, run `bun run unlink` from the checkout: it removes both links (or both shims on Windows) and leaves anything else in the directory alone.

`plasma` launches `plasma-tui` from next to its own executable. To use another build, set `PLASMA_TUI_BIN` to its path. If the client is missing or its version does not match, `plasma` stops with the build command instead of starting.

### 2. Start it in a project

```sh
cd ~/code/my-project
plasma
```

The first launch starts a background server, then opens the TUI. The TUI does not take over the screen: it draws a small viewport at the bottom of the terminal, and everything above it is ordinary scrollback. An empty session is only the prompt, a rule and a status line:

```text
────────────────────────────────────────────────────────────
› ▊
~/code/my-project main
```

### 3. Connect a provider

From the shell, run `plasma auth login` and pick a provider, or export its key (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, …) before you start `plasma`. A key entered through `auth login` is saved in the credential store. In the TUI, `ctrl+m` opens the model list; `enter` switches the session's model.

To use a local or self-hosted endpoint instead, add it under `providers` in `plasma.json` (see [Providers and models](#providers-and-models)).

### 4. Send a prompt

Type a task and press Enter:

```text
add a --json flag to the export command and a test for it
```

The agent reads the code, edits files and runs commands. Tool calls are summarised in one line per run (`✓ 3 calls · 1 write · 2 commands · 4.1s`); `ctrl+o` expands the newest run. Press `ctrl+c` at any time to interrupt it. The session stays ready for your next prompt.

### 5. Run a workflow

For a bigger task, let the built-in Ultra workflow drive. Ask for it in a prompt (`use the ultra workflow to add a --json flag to export`) and the agent starts it with its `workflow` tool. Or press `ctrl+w`, pick `ultra` under the definitions and press `enter`; the first launch asks for consent (`o` once, `a` always, `d` deny). A run launched from `ctrl+w` gets no task text, so it works from the session's goal.

Ultra plans, explores in parallel, implements, runs your verify commands, repairs up to 3 times, and reviews. Watch it on the workflow line above the prompt, or open the progress view from `ctrl+w`.

For a task that needs many agents, include `ultracode` in the prompt and the agent writes a workflow for it, starts it in the background, and reports back with one result. `ctrl+w` lists the runs; `w` in a run's progress view saves its script as a reusable workflow.

<details>
<summary>Next steps: verify commands, a goal, and a project config</summary>

Tell workflows how to check their work. Create `plasma.json` in the project root:

```json
{
  "workflow": { "verify": ["bun test", "bun run typecheck"] }
}
```

Then ask the agent for a goal:

```text
set a goal: the export command supports --json
```

The agent records acceptance criteria and evidence with its `goal` tool; Ultra's last phase is an acceptance check. Once every criterion has met evidence, the agent ends its completion reply with `GOAL COMPLETE` and the harness completes the goal.

</details>

---

The desktop GUI moved to its own repository, [superaligned-to/plasma-gui](https://github.com/superaligned-to/plasma-gui).

---

## How it works

plasma is four layers. The TUI is only a client; the server owns every session.

```text
┌───────────────────────────────┐            ┌──────────────────┐        ┌───────────────────────────────────────┐
│ TUI (Rust)                    │ ─────────▶ │ server           │ ─────▶ │ core runtime                          │
│ crates/plasma-tui          │  HTTP+SSE  │ packages/server  │        │ packages/core                         │
│ crates/plasma-tui-core     │ ◀───────── │ HttpApi from     │        │ sessions · runner · tools · agents ·  │
│ crates/plasma-protocol │   events   │ packages/protocol│        │ workflows · tasks · MCP · providers   │
└───────────────────────────────┘            └──────────────────┘        └──────────────────┬────────────────────┘
                                                                                            │ packages/ai
                                                                                            ▼
                                                   SQLite ~/.local/share/plasma/plasma-<channel>.db
```

- **TUI** (`crates/plasma-tui*`) is a Rust client built on ratatui. `plasma-protocol` is a hand-written HTTP and SSE client for the server contract in `packages/protocol/openapi.json`, with a contract test that fails when an operation it calls drifts. `plasma-tui-core` is the `AppState` reducer. `plasma-tui` owns the terminal, the keys and the inline rendering. The CLI spawns it and hands it the server's address and credentials on stdin.
- **Server** (`packages/server`) exposes a typed HTTP API with an event stream, and serves its schema at `/openapi.json`.
- **Core** (`packages/core`) holds sessions, the runner, agents, tools, permissions, workflows, tasks, the mailbox, MCP, providers and storage.
- **AI** (`packages/ai`) is the model transport layer: provider protocols, streaming, native compaction.

### The background service

`plasma` does not run the agent inside the TUI process. It finds or starts one local background server per channel:

1. It reads the registration file `~/.local/state/plasma/service-<channel>.json` (URL, PID, version, password; mode 0600).
2. If no healthy server is registered, it spawns `plasma serve --service`, which binds `127.0.0.1` on the channel's port (49376 for `stable`, 49377 for `local`).
3. If the registered server runs a different build, the client stops it and starts the new one. You see `◆ plasma · restarting background server (version mismatch)` on stderr.
4. The CLI spawns `plasma-tui` and writes the server URL and credentials to its stdin as one JSON line, so the password never appears in the process list. The TUI connects with HTTP basic auth (user `plasma`, password from the service config).

Because sessions live in the server, closing the TUI does not stop a running agent, and several TUIs can attach to the same sessions. `--standalone` runs a private server that exits with the TUI instead. `plasma serve` runs only the server.

### A prompt, step by step

1. **Admit.** The TUI posts the prompt. Core writes it to a durable inbox row and wakes the session.
2. **Assemble.** The runner delivers inbox items, then builds the request: instructions (system, `AGENTS.md`, skills, goal), history since the last compaction checkpoint, and the tool list.
3. **Stream.** One model call per step. Stream events go on the bus; a projector turns them into message rows; the server forwards them to the TUI.
4. **Act.** Tool calls run inside the step. Permission checks allow everything except what a `deny` rule matches.
5. **Continue or settle.** The runner loops until the model stops calling tools, then the session goes idle. Near the context limit, compaction writes a checkpoint first.

Every step is snapshotted into a private git repository under the data directory, which is what undo (the server's `session.revert.*` operations) restores from. [`docs/architecture.md`](docs/architecture.md) has the ownership table for each subsystem.

---

## Concepts

| Term | Meaning |
|---|---|
| **Session** | One conversation with the agent, stored in SQLite. New IDs start with `pl_`. See [Sessions](#sessions). |
| **Location** | A project directory. Per-location services (tools, permissions, MCP, providers) are created once per directory. |
| **Service** | The background server that a channel's clients share. See [The background service](#the-background-service). |
| **Channel** | `stable` for the installed binary, `local` for source runs. Each has its own database, server, port and log. |
| **Agent** | A system prompt, a model and permission rules. `build` (shown as "Plasma") is the only built-in agent; subagents are the ones you define. |
| **Step** | One model call and the tool calls it makes. |
| **Tool** | Something the agent can do: `read`, `edit`, `shell`, `subagent`, `workflow`, … See [Agents and tools](#agents-and-tools). |
| **Permission rule** | `{action, resource, effect}`. `deny` blocks; `allow` and `ask` both run. |
| **Task** | A child session with a status: a subagent, a workflow task or a teammate. |
| **Workflow** | A TypeScript script the server runs step by step, journaling each step so it can resume. |
| **Run** | One execution of a workflow. One active or paused run per session. |
| **Ultra** | The built-in workflow: plan, explore, implement, verify, repair, review, acceptance. |
| **Goal** | A standing objective for a session, with acceptance criteria. The agent sets and completes it with its `goal` tool once every criterion has met evidence. |
| **Criterion** | One acceptance condition of a goal, with recorded evidence (`met` or `unmet`). |
| **Mailbox** | Durable messages between sessions. A message to an idle session arrives as a prompt. |
| **Team** | Named background teammates started with `team_spawn`, sharing a task list. |
| **Model tier** | `fast`, `standard` or `strong`: names that workflows and subagents use instead of a model ID. |
| **Variant** | A model's effort or thinking setting, written `provider/model#variant`. |
| **Compaction** | Summarizing older history into a checkpoint when the context fills up. |
| **Skill** | A `SKILL.md` folder of instructions the agent can load on demand. |
| **Command** | A Markdown prompt template that the server lists; it shows up in the `/` popup. |
| **Hook** | A shell command run on a lifecycle event (before a tool, after a task, …). |
| **Leader key** | `ctrl+x`. A binding shown as `ctrl+x t` means press `ctrl+x`, release, then `t`. In the Rust TUI only the reasoning toggle uses it. |

---

## Configuration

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
- **OpenCode config is not read.** `opencode.json`, `.opencode/plasma.json` and `~/.config/opencode` are ignored, so an installed `opencode` keeps its own setup. Only skills and commands under `.opencode/` and `~/.config/opencode/` load (see [Skills and commands](#skills-and-commands)). To carry a config over, copy it: `cp ~/.config/opencode/opencode.json ~/.config/plasma/plasma.json`.
- **See what loaded.** `plasma debug config` lists every config source in order.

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
- `hooks`, `workflow`, `goal`, `compaction`: see the matching [Features](#features) subsections.

The model IDs and the MCP URL are placeholders; the keys and shapes are real.

### Configuration reference

#### Top-level keys (`plasma.json`)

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
| `database` | `{retention_days?, keep_recent_runs?, size_warning_mb?}` | 30 days, 50 runs, 512 MiB | Retention for finished workflow runs. See [`database`](#database). |
| `media.image` | `{auto_resize?, max_width?, max_height?, max_base64_bytes?}` | — | Image attachment handling. |
| `websearch` | `false` or `{provider}` | — | Web search provider for the `websearch` tool. |
| `plugins` | list of package names or `{package, options?}` | — | Server plugins. Manage with `plasma plugin`. |
| `worktree.directory` | path | — | Parent directory for new git worktrees. |
| `warming` | boolean or `{prompt?, interval?, duration?}` | `false` | Keep-alive requests for recent sessions. |

#### `database`

Finished workflow runs are history, not state. On startup and hourly, the server deletes `workflow_run` rows in `completed`, `failed` or `cancelled` state whose completion is older than `retention_days`, and their `workflow_step` rows go with them through the foreign key cascade. Queued, running, waiting and paused runs are never touched, and the newest `keep_recent_runs` runs are always kept even when they are older than the window. When the pass deletes anything it checkpoints and runs `VACUUM`, so the file shrinks instead of growing without bound.

When the database (including its WAL) is larger than `size_warning_mb` at startup, the server logs a warning with the size, the threshold and the retention policy. Set the keys in `plasma.json`:

| Key | Type | Default | Description |
|---|---|---|---|
| `retention_days` | integer | `30` | Age at which finished workflow runs are deleted. |
| `keep_recent_runs` | integer | `50` | Most recent runs never deleted, whatever their age. |
| `size_warning_mb` | integer | `512` | Database size that triggers the startup warning. |

#### `providers.<id>`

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
| `oauth` | — | `false` or `{client_id, client_secret, scope, callback_port, redirect_uri, auth_server_metadata_url}` | OAuth settings; run `plasma mcp auth <name>` to log in. |
| `disabled` | yes | yes | Keep the entry but don't start it. |
| `timeout` | yes | yes | Per-server timeout. |
| `codemode` | yes | yes | Default `true`. |

### TUI settings

`~/.config/plasma/cli.json` holds the terminal client's settings. The CLI owns the file and is its only writer; the Rust TUI reads it at startup and never writes it. `PLASMA_CLI_CONFIG_CONTENT` is laid over it. There is no settings page in v1: edit the file. The keys the Rust TUI honours:

| Key | Default | Description |
|---|---|---|
| `keybinds` | — | `{"<keybind id>": "key,key" \| "none"}`. The Rust TUI binds 15 ids; see [`docs/cheatsheet.md`](docs/cheatsheet.md). `keybinds.leader` sets the first key of the reasoning toggle's sequence. |
| `theme.name` | — | Accepted and mapped to the one Console palette. Any old theme id loads without a warning. See [Theme and terminal tiers](#theme-and-terminal-tiers). |
| `session.thinking` | `show` | `show` or `hide`: reasoning visibility the first time a session is shown. `ctrl+x t` toggles it per session. |
| `terminal.kitty_keyboard` | `true` | Request the Kitty keyboard protocol when the startup probe says the terminal supports it. |
| `terminal.title` | `true` | Update the window title (`plasma`, `plasma · input needed`). |

Keys written for the earlier TypeScript TUI (`tabs.*`, `diffs.*`, `mouse`, `animations`, `leader.timeout`, `scroll.*`, `cursor.*`, `prompt.*`, `attention.*`, …) still parse and are ignored. `session.verbosity`, `session.grouping`, `session.markdown` and `terminal.copy` are read but have no effect in v1. [`docs/settings.md`](docs/settings.md) has the details, including the TUI's own `state.json` and its log.

### Environment variables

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

---

## Features

### Autonomy and permissions

The agent never waits for you. There is no approval mode, no plan mode and no build/plan toggle. When a tool call is checked:

1. The agent's rules are gathered in order: its built-in rules, then the global `permissions` from every config file, then the agent's own `permissions`.
2. The **last** matching rule wins. With no match the result is `ask`.
3. If the result is `deny`, the call fails and the model is told why. Anything else, `allow` or `ask`, runs.

So `deny` is the only effect that changes behaviour. That is also how a read-only agent you define stays read-only: deny everything, then allow a short list of reading tools.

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
- `plasma run` rejects a permission request that still resolves to ask (only a plugin's `permission.evaluate` hook can produce one) unless you pass `--auto`.
- An old `permission_mode` config key or `session.permissions` in `cli.json` is ignored.

### Sessions

A session is a conversation stored in the database. New session IDs start with `pl_`; older `ses_` IDs still load.

| Action | How |
|---|---|
| Open on start | `plasma` opens the newest top-level session; `plasma -s <id>` opens that one |
| New session | Submitting a prompt with no session open creates one. The Rust TUI v1 has no new-session key; `plasma run` starts a headless one |
| Switch sessions | `ctrl+s` opens the sessions overlay; type to filter, `enter` switches |
| Rename, delete | `plasma session rename <id> <title>`, `plasma session delete <id>` |
| Export, import | `plasma session export [id]`, `plasma session import <file>` |

Fork, compact, undo, the context breakdown and transcript search are server operations (`plasma api session.fork`, `session.compact`, `session.revert.*`). The Rust TUI v1 has no commands for them; your terminal's own scrollback search covers the transcript.

**Interrupting.** `ctrl+c` stops whatever is running: generation, a tool, a foreground subagent, a retry wait. One press is enough. The session is left idle and ready. With nothing running, `ctrl+c` clears the draft, and on an empty draft it quits. `esc` never interrupts: it closes popups and overlays and returns from a child session. A running workflow pauses with `p` in its progress view, or when one of its task sessions is interrupted.

**Steering.** `enter` while the agent works steers it: the prompt is delivered at the next safe step boundary.

**Compaction.** When the context nears the model's window (leaving `compaction.buffer` free, 10% by default), plasma writes a checkpoint: older history becomes a summary, or a provider-native compaction where the model supports one, and the last `compaction.keep.tokens` (15000) stay verbatim. Older rows stay in the database. A checkpoint that can't fit the window is refused rather than written.

**Retry.** `ctrl+r` submits the newest rejected prompt again.

**Long sessions.** A session switch writes the recent page (the last 50 messages plus the last turn) to the terminal, with one line that says older history exists. `ctrl+l` writes the retained history again at the current width.

### Goals

A goal is a standing objective that stays in the agent's instructions until it is completed, paused or cleared.

Ask the agent to set, pause or clear a goal; it uses its `goal` tool. The Rust TUI v1 has no goal command or goal indicator.

- Acceptance criteria and completion belong to the agent's `goal` tool.
- Workflows record evidence against each criterion (`met` or `unmet`). Ultra's last phase is an acceptance check.
- The agent records met evidence for every criterion, then ends its completion reply with a line containing only `GOAL COMPLETE`; the harness completes the goal. The agent can also call `goal` with `complete` once every criterion is met. Goals without criteria cannot complete through either agent path. Set a new goal to reopen a completed one, or delete it.
- `goal.auto_continue` sends up to 20 "continue" prompts while the goal is active (on by default; set it to `false` to hand pacing back to you). A completion claim stops continuation even if evidence is missing, but only closes the goal when all criteria are met. Interruption, failure or exhausting the allowance pauses the goal.
- `goal.auto_complete: true` completes the goal as soon as every criterion is met, even without a completion claim.
- Goals belong to the top-level session, not to a subagent's session.

### Workflows

A workflow is a TypeScript script the server runs step by step. Every step is journaled with a fingerprint of its input, so a run survives interrupts, restarts and failures.

Ask the agent to run a workflow and it starts one with its `workflow` tool, with your task as input. Or press `ctrl+w` (or `/workflows`), pick a definition and press `enter`; the TUI asks for launch consent and starts the run without task text, so it works from the session goal. While a run exists, the workflow line above the prompt shows it, and `enter` on the run in `ctrl+w` opens its progress view to pause, resume, stop, restart an agent or save the script.

**Ultra.** The built-in workflow, "Plan, explore, implement, verify, review and fix a coding task, sized to the task":

Every phase runs on the main agent; the plan, explore, review and acceptance prompts ask it not to change files.

| Phase | Tier | What happens |
|---|---|---|
| Plan | strong | Plan: size, steps, what to explore, verify commands, criteria. |
| Explore | fast | Up to 4 parallel explorations. Skipped for small tasks. |
| Implement | strong | Makes the change. |
| Verify | shell | Runs `workflow.verify`. On failure, up to 3 repair tasks (`Repair 1/3` …); still failing fails the run. |
| Review | strong | Reviews the change. Skipped for small tasks. |
| Fix | — | Runs only when the review has blocking findings. |
| Acceptance | standard | Checks each goal criterion and records evidence. Runs when the goal has criteria. |

Without `workflow.verify`, Ultra uses the planner's proposed commands, run through your shell permission rules.

**Controls.** All keys are in the progress view; see [`docs/workflows.md`](docs/workflows.md#using-workflows-in-the-tui).
- `p` pauses a run, and resumes a paused or waiting one: finished steps replay from the journal and the interrupted one runs again. After a server restart, running runs are marked paused; `p` continues them.
- `s` stops the run, `r` restarts the selected agent as a new attempt, `w` saves the script, `f` filters agents by state.
- `enter` drills from phases to agents to one agent's detail; `esc` goes back.
- A launch from the TUI asks once, always or deny. An `always` answer is remembered per project and script digest in `state.json`; `/approvals` lists and revokes them.
- One active or paused run per session.

**Writing a workflow.** Put a file in `.plasma/workflows/<name>.ts` (project) or `~/.config/plasma/workflows/<name>.ts` (global). Project files override global ones, which override built-ins, by name. Three forms are accepted:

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
- **Worktree isolation.** `isolation: "worktree"` (and, automatically, concurrent writing tasks in a workflow) runs a task in its own git worktree. A worktree with no changes is removed when the task ends; one with commits is kept on a `plasma/<task>` branch, and its path is reported. plasma never deletes a worktree that has changes.
- **Teams.** A team exists only when the agent creates one: `team_spawn` adds a named background teammate. Teammates share the `tasklist` tool and reach each other by name with `message`.
- **Mailbox.** Messages (`message`, `request`, `result`, `event`) are durable rows with a read time. A message to an idle session is delivered as a synthetic prompt.

**Seeing them.** `ctrl+a` lists the children of the active session (child sessions and parented workflow tasks) with state, agent, cost and age; `enter` opens one. `enter` on an empty draft opens the newest child, and `esc` returns to the parent. The status line shows `N agents` while children run. Workflow tasks also appear in the run's progress view.

### Agents and tools

| Agent | Mode | What it does |
|---|---|---|
| `build` ("Plasma") | primary | Runs tools autonomously; your deny rules still apply. |
| `general` | subagent | General work. Cannot ask questions, start subagents, teams or workflows. |
| `explore` | subagent | Read-only: `grep`, `glob`, `read`, `webfetch`, `websearch`. |
| `planner` | subagent | Read-only planning: `grep`, `glob`, `read`, and `git status/diff/log/show/ls-files/grep`. |
| `review` | subagent | Read-only review, same tools as `planner`. |
| `compaction`, `title`, `summary` | hidden | Internal: summaries and titles. |

Add or override agents under `agents` in config, or as Markdown files in `agent(s)/`. `@<agent>` in the prompt hands a prompt to a subagent. `plasma debug agents` lists what loaded.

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

- **Catalog.** Providers and models come from a bundled models.dev snapshot. Nothing is fetched unless you set `PLASMA_MODELS_FETCH=1`.
- **Connect.** `plasma auth login` connects a provider or integration. `plasma auth list`, `auth switch` and `auth logout` manage saved accounts.
- **Custom providers.** Add them under `providers` in `plasma.json`. The schemas are **OpenAI Chat Completions** (vLLM, llama.cpp, LM Studio, Ollama, LiteLLM), **OpenAI Responses** and **Anthropic Messages**.
- **Credential store.** API keys entered through `plasma auth login` are stored in the `credential` table of the local database, never in a config file. `{env:…}` and `{file:…}` references stay in the file.
- **Local models.** LM Studio, Ollama and vLLM are probed only when config names them (`"providers": {"ollama": {}}`). Any other OpenAI-compatible provider on localhost lists its models automatically.
- **Picking a model.** `ctrl+m` opens the models overlay; type to filter, `enter` switches the session's model. `plasma models` lists them from the shell. Set a default with `model` in `plasma.json`.
- **Model tiers.** `model_tiers.fast`, `.standard` and `.strong` name models for workflows and subagents. Ultra explores on `fast` and plans, implements and reviews on `strong`. Unset tiers use the session model.

### Skills and commands

plasma reads [Agent Skills](https://agentskills.io) (`SKILL.md` with `name` and `description` frontmatter) from its own directories and from where other agents and [`npx skills`](https://github.com/vercel-labs/skills) install them.

| Scope | Locations, lowest to highest precedence | Default |
|---|---|---|
| global | Claude Code plugins and `~/.claude/skills` | off |
| global | `~/.config/opencode/skill(s)` | on |
| global | `~/.config/agents/skills`, `~/.agents/skills` | on |
| global | `~/.config/plasma/skill(s)`, `skills` paths in the global config | on |
| project | `<dir>/.claude/skills` | off |
| project | `<dir>/.opencode/skill(s)` | on |
| project | `<dir>/.agents/skills` | on |
| project | `<dir>/.plasma/skill(s)`, `skills` paths in project config | on |

A later skill with the same name replaces an earlier one, so project beats global and plasma's own directories beat other agents'. New skills are picked up without a restart. `metadata.plasma/autoinvoke: false` hides a skill from automatic use; ask the agent to load it by name.

Commands (`command(s)/*.md` prompt templates) follow the same scope order, including OpenCode's `command(s)` directories.

```sh
plasma skills install vercel-labs/agent-skills --skill frontend-design   # into ./.agents/skills
plasma skills install owner/repo#v1 -g                                    # into ~/.agents/skills
plasma skills install ./my-skills -y                                      # every skill found
plasma skills list
plasma skills remove frontend-design [-g]
```

`install` (alias `add`) finds skills the way `npx skills add` does, never runs code from the source, and writes the same `skills-lock.json` / `~/.agents/.skill-lock.json` entries, so `npx skills list` and `update` keep working.

**Claude Code.** Claude Code skills, commands, enabled plugins and MCP servers load only when you turn them on with `"compat": {"claude": {"skills": true, "mcp": true}}` in `plasma.json`. plasma never writes Claude Code's files. See [`docs/skills.md`](docs/skills.md).

### MCP servers

Add servers under `mcp.servers` (see the [reference](#mcp-server-entries)), or from the shell:

```sh
plasma mcp add github -- github-mcp-server stdio           # local, into the project config
plasma mcp add docs --url https://mcp.example.com/mcp --global   # remote, into the global config
plasma mcp auth docs                                        # OAuth login for a remote server
plasma mcp list
```

- Servers from the global config run once per server process and are shared by every project; project servers run per project.
- stdio servers run in their own process group and retry a timed-out cold start.
- `plasma mcp list` shows each server's status. The Rust TUI v1 has no MCP view.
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

- The command gets the event as JSON on stdin, plus `PLASMA_HOOK_EVENT`, `PLASMA_PROJECT_DIR` and `PLASMA_SESSION_ID`.
- `matcher` is an exact name, names joined with `|`, or a regular expression.
- Exit 0 continues; stdout may be `{"decision": "block", "reason": "…"}` or add `context`. Exit 2 blocks, with stderr as the reason. Other exit codes are reported and ignored.
- `timeout` defaults to 30000 ms. A command that starts with `plasma ` runs this same binary.

### Theme and terminal tiers

The Rust TUI v1 has one palette, Console. Colour only carries state: running (amber), waiting (blue), done (green), failed (red), queued (grey). Agent roles get an emoji mark (🧭 planner, 🔎 explore, 🛠️ build, 🔍 review, 🧪 verify), never a colour. There is no theme picker, no light palette and no custom theme file in v1; `theme.name` in `cli.json` is accepted and maps to Console.

Two tiers adapt the palette to your terminal without moving any column:

- **Colour:** `truecolor`, `256`, `16` or `mono`. `PLASMA_COLOR` wins, then `NO_COLOR` (mono, bold kept), then `COLORTERM` and `TERM`. Anything unrecognised gets 16 colours. `TERM=dumb` is refused with a message.
- **Glyphs:** `blocks` or `ascii`. `PLASMA_GLYPHS` wins; `LC_ALL=C` or `LC_CTYPE=C` gives ASCII. `PLASMA_EMOJI=off` replaces role emoji with two-letter marks.

[`docs/themes.md`](docs/themes.md) has the role table and the detection rules.

### The interface

The TUI never switches to the alternate screen. Finished output is written once into your terminal's scrollback, so you scroll, search and copy with the terminal. Only a small viewport at the bottom is live (a third of the height, 6 to 22 rows), stacked top to bottom:

| Region | What it holds |
|---|---|
| Live tail | The open turn, the newest tool run, and anything held behind a pending request. |
| Request zone | A pending permission (`a` allow once, `s` allow always, `d` reject) or a form. |
| Workflow line | The active session's run: name, phase, agents, bar, percentage, elapsed or `resumes in`, cost. |
| Prompt | The draft behind `›`. `!` on an empty draft switches to shell mode; `esc` leaves it. |
| Status line | Model, `ctx N%` with a bar, `↑in ↓out`, cost, directory and branch, `N agents`, `N waiting`, `reasoning off`, connection state or `new output`. |

A finished block is committed to scrollback only when it is complete, is not the newest tool run, and no request is pending. `ctrl+o` expands the newest tool run. A session switch clears the screen's scrollback and writes the recent page of the new session; `ctrl+l` writes history again at the current width.

Overlays (`ctrl+s` sessions, `ctrl+m` models, `ctrl+a` tasks, `ctrl+p` commands, `ctrl+w` workflows, `ctrl+g`, `f1` or `?` help) open above the prompt and filter as you type; `enter` selects, `esc` closes. `/` opens the slash-command popup with the client's commands (`/help`, `/new`, `/goal`, `/models`, `/settings`, …) and the ones the server lists, and `@` the mention popup for agents and files.

Below 60 columns the status line keeps only the model, the context percentage, `N waiting` and the connection state. [`docs/tui-interfaces.md`](docs/tui-interfaces.md) has the full screen contract.

**Exit.** `ctrl+c` on an empty, idle prompt quits. The terminal is restored on quit, on a panic and on SIGTERM, SIGINT or SIGHUP.

### Terminal notes

- **No mouse capture.** The TUI never turns on mouse reporting, so selection and copy are always the terminal's.
- **Newlines.** `enter` submits. `ctrl+j` and `alt+enter` always insert a newline; `shift+enter` does where the terminal reports it (the Kitty keyboard protocol). Terminals that send a bare Enter for Shift+Enter submit instead; in tmux 3.2+ run `set -s extended-keys on`.
- **Kitty keyboard protocol.** Requested only when a startup probe says the terminal supports it. If a terminal accepts it but misreports keys, set `"terminal": {"kitty_keyboard": false}` in `cli.json`. Without it, `ctrl+m` arrives as `enter`; rebind `model.list` if you need the models overlay on such a terminal.
- **Clipboard.** Copies are sent with OSC 52, which terminals never acknowledge, so the TUI says the copy is unconfirmed. In tmux, forward OSC 52 with `set -g set-clipboard on`.
- **Scrollback clearing.** A session switch sends `CSI 3 J` to drop the old session's scrollback. Terminals and multiplexers that ignore it keep the old rows above the new page.
- **Logs.** The TUI logs to `~/.local/share/plasma/log/tui.log` (mode 0600, redacted, rotated at 2 MiB). After a crash it restores the terminal and prints that path.
- **Windows.** Use Windows Terminal or another console with VT support. Logs and state go under `%USERPROFILE%\.local`, which has no mode bits; the profile directory's ACL protects them.

---

## Cheatsheet

Every key, its keybind id for rebinding, and every slash command is in [`docs/cheatsheet.md`](docs/cheatsheet.md). The keys you use most:

| Key or command | What it does |
|---|---|
| `enter` | Send the prompt (steers a running agent); on an empty draft, open the newest child session |
| `shift+enter`, `alt+enter`, `ctrl+j` | Newline |
| `ctrl+c` | Interrupt the running turn; otherwise clear the draft; on an empty draft, quit |
| `esc` | Close a popup or overlay, leave shell mode, return to the parent session |
| `ctrl+s` | Sessions |
| `ctrl+m` | Models |
| `ctrl+a` | Child agents of this session |
| `ctrl+p` | Commands the server lists |
| `ctrl+w` or `/workflows` | Workflow runs and definitions |
| `ctrl+g`, `?` (empty draft), `f1` | Help |
| `ctrl+x t` | Show or hide reasoning for this session |
| `ctrl+o` | Expand the newest tool run |
| `ctrl+l` | Write the transcript again at the current width |
| `ctrl+r` | Retry the newest rejected prompt |
| `ctrl+u` | Clear the draft |
| `alt+↑` / `alt+↓` | Previous / next submitted prompt |
| `!` on an empty draft | Shell mode |
| `a` · `s` · `d` | Permission: allow once · allow always · reject |
| `p` · `s` · `r` · `w` · `f` | Progress view: pause or resume · stop · restart agent · save script · filter |
| `o` · `a` · `d` | Workflow launch: once · always · deny |
| `/approvals` | Saved workflow launch approvals |
| `/init` · `/review [commit\|branch\|pr]` | Guided `AGENTS.md` setup · review changes |

---

## Screenshots

Taken from the real Rust binary in a real PTY against a mock provider, in the truecolor tier. `script/screenshots/take.sh` regenerates them.

| | |
|---|---|
| ![Start](docs/screenshots/home.png) | ![Session](docs/screenshots/session.png) |
| Start: the inline viewport at the bottom, with the prompt and the status line | A session: committed history in scrollback, a summarised tool run and the status line |
| ![Permission](docs/screenshots/permission.png) | ![60 columns](docs/screenshots/narrow-60.png) |
| A permission request in the request zone, with `1 waiting` in the status line | 60 columns: the status line keeps its primary segments |
| ![ASCII tier](docs/screenshots/ascii.png) | |
| `PLASMA_GLYPHS=ascii`: every glyph has an ASCII form, and columns do not move | |

---

## For AI agents

This section is written for coding agents that install, configure or change plasma. Humans can skip it.

### Where to read

| File | What it holds |
|---|---|
| `README.md` | This document: concepts, config reference, features, CLI. |
| `AGENTS.md` | The contract for agents changing this repository: dependency direction, style, tests, commits. |
| `docs/architecture.md` | Which package and service owns what; the session data flow. |
| `docs/workflows.md` | Workflows, tasks, mailbox, hooks. |
| `docs/cheatsheet.md` | Every TUI key (with its keybind ID) and slash command. |
| `docs/tui-interfaces.md` | The Rust TUI's screen contract: viewport, commit rules, overlays, narrow widths. |
| `docs/settings.md`, `docs/skills.md`, `docs/themes.md` | `cli.json`, `state.json` and logs; skill locations; the Console palette and terminal tiers. |
| `docs/harnesses.md` | Server-owned Codex and Claude Code configuration, state, recovery, and real-CLI test lane. |
| `docs/upstream.md` | Upstream relationship and intentional divergences. |
| `packages/schema/src/config.ts` | The config schema itself. |
| `GET /openapi.json` | The live API schema of a running server (`plasma api` calls it). |

### Rules

- **Configure through files.** Runtime behaviour lives in `plasma.json(c)` (project, or `~/.config/plasma/`) and reloads live; TUI behaviour lives in `cli.json` and is read when the TUI starts. Use the plural keys (`providers`, `permissions`, `agents`, `mcp.servers`).
- **Never write a secret into a config file.** Use `{env:NAME}`, or have the user run `plasma auth login` so the key lands in the credential store.
- **Restrict with deny rules.** There is no approval mode to lean on. If something must not happen, add a `deny` rule; don't add global `allow` rules, which can undo read-only agents.
- **Verify what loaded.** `plasma debug config`, `plasma debug agents`, `plasma debug paths` and `plasma mcp list` show the effective state.
- **Don't touch `opencode` files.** plasma doesn't read `opencode.json`; never write one for it.

### Recipes

**Run a task headless and parse the result**

```sh
plasma run --format json -m anthropic/claude-sonnet-4-5 "add a --json flag to export"
```

`--format json` prints one JSON object per line with a `type` of `step_start`, `text`, `reasoning`, `tool_use`, `step_finish` or `error`. Add `-c` or `-s <id>` to continue a session, `-f <file>` to attach files.

**Add a verify gate and run Ultra**

1. Write `{"workflow": {"verify": ["bun test"]}}` to the project's `plasma.json`.
2. From inside a session, start `ultra` with the `workflow` tool (`action: "start"`) and the task as input. In the TUI, a person can launch it from `ctrl+w`.

**Add a project workflow**

1. Create `.plasma/workflows/<name>.ts` with `workflow("<name>", async (ctx) => { … })`.
2. It appears in the TUI's `ctrl+w` list and to the `workflow` tool immediately.

**Add an MCP server**

```sh
plasma mcp add <name> -- <command> <args…>       # or --url <url> for a remote server
plasma mcp list
```

**Change a keybind**

Merge `{"keybinds": {"<id>": "<key>"}}` into `~/.config/plasma/cli.json`. The IDs the Rust TUI binds, and the chord forms each accepts, are in `docs/cheatsheet.md`; `"none"` unbinds. The TUI reads the file when it starts.

### Conventions for changing this repository

From [`AGENTS.md`](AGENTS.md):

- Dependencies point from `schema` to `core` and `protocol`, then to `server`. `client` depends only on `schema` and `protocol`. The Rust TUI reaches it only through `crates/plasma-protocol`.
- After changing the protocol or the server `HttpApi`, run `bun run generate` in `packages/client` and in `packages/protocol`, then `cargo test -p plasma-protocol --test contract`. Never edit generated client files.
- Never add runtime calls to hosted OpenCode services; provider integrations run only when the user configures them.
- Tests run per package (`cd packages/core && bun run test`), never from the root. `bun run check` is the full lint and typecheck for TypeScript. Rust: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` from the root.
- Branches are at most three hyphenated words, no prefixes. Commits and PR titles are `type(scope): summary`.
- Style TUI text by semantic role (`TextRole` in `crates/plasma-tui/src/theme.rs`), never by its current colour.

---

## CLI reference

```text
plasma [directory] [-c] [-s <id>] [--prompt <text>] [--standalone | --server <url>] [--print-logs]
```

| Flag | Description |
|---|---|
| `directory` | Project to open (default: the current directory). |
| `-c`, `--continue` | Continue the last session. |
| `-s`, `--session <id>` | Continue a specific session. |
| `--prompt <text>` | Start with this prompt. |
| `--standalone` | Run a private server that exits with the TUI, instead of the background service. |
| `--server <url>` | Connect to a server at this URL (uses `PLASMA_PASSWORD`). |
| `--print-logs` | Print logs to stderr (server logs need `--standalone`). |
| `--help`, `--version` | Help, and the build version (`<version>+<commit>`). |

"Server flags" below means `--standalone` and `--server <url>`.

| Subcommand | Description |
|---|---|
| `plasma run [message…]` | Headless run. Flags: `-c`, `-s <id>`, `--fork`, `-m provider/model[#variant]`, `--agent`, `--format default\|json`, `-f <file>` (repeatable), `--title`, `--thinking`, `--auto`, server flags. |
| `plasma serve` | API server only. `--hostname` (default `127.0.0.1`), `--port` (default random), `--cors <origin>`, `--service`, `--stdio`. |
| `plasma service start\|stop\|restart\|status` | Manage the background server. |
| `plasma service get [key]`, `set <key> <value>`, `unset <key>` | Service config: `hostname`, `port`, `password`, `cors`, `env`. `set`/`unset` stop the service first. |
| `plasma models` | List available models. |
| `plasma auth list\|login\|logout\|switch` | Manage provider and integration accounts. `login [target] [--method] [--answer k=v]`. |
| `plasma mcp list\|add\|auth\|logout` | Manage MCP servers. `add <name> [-- command…] [--url] [--header k=v] [--env k=v] [--global]`. |
| `plasma skills install\|list\|remove` | Aliases `add`, `ls`, `rm`. `install <source> [-g] [-s name…] [-y] [--force]`. |
| `plasma plugin list\|add\|check\|update\|remove` | Manage server plugins. |
| `plasma session list [-n N] [--format table\|json]` | Top-level sessions in this project, newest first. |
| `plasma session rename <id> <title>` | Rename a session. |
| `plasma session delete <id>` | Delete a session and its children. |
| `plasma session prune --older-than <days> [--archived] [--dry-run]` | Delete old sessions across all projects. |
| `plasma session export [id] [--sanitize]`, `session import <file\|url> [--directory]` | Export or import a session as JSON. |
| `plasma db vacuum` | Reclaim database space. Stop the service and close every TUI first. |
| `plasma reload` | Reload configuration on the running server. |
| `plasma api <operationId \| METHOD path>` | Call the running server. `-d <body>`, `-H name:value`, `--param k=v`. |
| `plasma debug agents\|config\|paths [name]` | Show loaded agents, config sources, or global paths. |

---

## FAQ and troubleshooting

**Does it ever ask before running a command?**
No. Rules that would ask run as allow. Add `deny` rules for anything that must never happen (see [Autonomy and permissions](#autonomy-and-permissions)).

**`plasma` says `plasma-tui is not installed` or reports a version mismatch.**
The CLI needs the Rust client next to it, built from the same revision. Run `bun run build` (it runs `cargo build --release -p plasma-tui` and copies the binary into `packages/cli/dist/`), or set `PLASMA_TUI_BIN` to a binary you built.

**`TERM=dumb cannot run the interactive client`.**
The TUI needs cursor addressing. Run it from a real terminal, or set `TERM=xterm-256color`. `plasma run` works without a terminal.

**Esc doesn't stop the agent.**
That is intended: `esc` only closes things. `ctrl+c` interrupts.

**Shift+Enter sends the prompt instead of adding a line.**
Your terminal sends a bare Enter. Use `ctrl+j` or `alt+enter`, or in tmux 3.2+ run `set -s extended-keys on`. See [Terminal notes](#terminal-notes).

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
Finished workflow runs are pruned after 30 days (see [`database`](#database)), and the file is vacuumed when a pass deletes anything. `plasma session prune --older-than 30` deletes old sessions; then stop the service and run `plasma db vacuum`. Undo snapshots are pruned after 14 days on their own.

**Where are the logs?**
`~/.local/share/plasma/log/plasma.log` (`plasma-local.log` for source runs) for the CLI and server; `plasma --standalone --print-logs` prints them to stderr. The TUI writes `~/.local/share/plasma/log/tui.log`; transcript bodies are left out unless `PLASMA_LOG_TRANSCRIPT=1`.

---

## Development

plasma is a lean fork of [OpenCode v2](https://github.com/anomalyco/opencode): the runtime and local server, with upstream's desktop and web apps, hosted services and distribution removed, and upstream's TypeScript TUI replaced by a Rust client in `crates/`. The Rust TUI is the only local client in this repository; the desktop GUI lives in [superaligned-to/plasma-gui](https://github.com/superaligned-to/plasma-gui). [`docs/upstream.md`](docs/upstream.md) lists what changed and how upstream changes are brought in.

```sh
bun install --frozen-lockfile
bun run fix:dependencies
cargo build -p plasma-tui                                  # the Rust client (debug)
PLASMA_TUI_BIN=$PWD/target/debug/plasma-tui bun run dev # CLI from source + that client (channel local)
PLASMA_TUI_DEV=1 bun run dev                               # same, using target/release then target/debug
bun run build                      # build packages/cli/dist/plasma and dist/plasma-tui
bun run link / bun run unlink      # manage ~/.local/bin/plasma
bun run check                      # full TypeScript gate
cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
cd packages/core && bun run test   # Bun tests run per package, never from the root
```

- Building the TUI needs Rust; `rust-toolchain.toml` pins 1.93.1 with rustfmt and clippy. There is no hot reload: rebuild and relaunch. The CLI checks `plasma-tui --version` against its own expected version before every launch.
- `script/smoke/tui-rust-smoke.sh` is the TUI release gate: a real PTY, the mock provider (`script/smoke/mock-openai.ts`) and isolated XDG directories. It covers launch, a streamed reply, a permission approval, an interrupt, quit and terminal restore, and checks that the server password reaches neither argv nor the log. It uses `target/debug/plasma-tui` unless `PLASMA_TUI_BIN` is set.
- `script/screenshots/take.sh` captures the screenshots above with the same PTY harness (`script/tui-pty.ts`).
- `crates/plasma-tui/tests/replay_bench.rs` holds the frame-time and memory budget; results are in [`docs/benchmarks.md`](docs/benchmarks.md). Issues tracked for this project are in [`docs/issues.md`](docs/issues.md).
- `.github/workflows/rust-tui.yml` runs the Rust format, lint and test lane, the OpenAPI drift check and the keybind manifest check.
- `.github/workflows/rust-tui.yml` runs the installer and smoke-runs `plasma --version` and `plasma-tui --version` on Linux (x64, arm64, Alpine musl), macOS (arm64, x64) and Windows x64.
- `.github/workflows/release.yml` can attach `darwin-arm64`, `darwin-x64`, `linux-x64` and `linux-arm64` builds to a tagged release. The repository and `./install.sh` remain the main way to install; it builds for the host, including musl Linux (`linux-x64-musl`, `linux-arm64-musl`).

### Repository layout

| Path | What it is |
|---|---|
| `packages/cli` | The `plasma` binary: command parsing, service discovery, headless `run`, `cli.json` and the keybind manifest, launching the TUI, build script |
| `crates/plasma-tui` | The Rust terminal UI binary `plasma-tui`: terminal, keys, inline rendering, overlays, workflow views, `state.json`, logs |
| `crates/plasma-tui-core` | The TUI's `AppState` reducer: sessions, transcript, composer, overlays, requests, workflows. No I/O |
| `crates/plasma-protocol` | The TUI's hand-written HTTP and SSE client, checked against `packages/protocol/openapi.json` |
| `packages/client` | Typed TypeScript client generated from the protocol, and service discovery (used by the CLI) |
| `packages/server` | HTTP API server with event streaming |
| `packages/protocol` | The API contract shared by server and client |
| `packages/core` | Runtime: sessions, runner, agents, tools, permissions, workflows, tasks, mailbox, MCP, providers, storage |
| `packages/ai` | Model transports and provider protocols |
| `packages/schema` | Shared schemas, including the config schema |
| `packages/plugin` | Plugin API for server plugins |
| `packages/codemode` | Confined code execution over schema-described tools (MCP codemode) |
| `packages/util` | Shared utilities: paths, logging, processes |
| `packages/http-recorder`, `packages/simulation` | Test support: recorded HTTP cassettes, simulated sessions |
| `packages/httpapi-codegen`, `packages/script` | Client code generation and build helpers |
| `script/` | Smoke tests, the PTY harness, screenshots, rename tooling, lint rules |
| `docs/` | Architecture, the terminal interface, workflows, settings, skills, themes, cheatsheet, benchmarks, upstream |
| `.plasma/` | This repository's own plasma config and skills |

---

## Security

- plasma runs commands and edits files without asking. Run it where that is acceptable, and write `deny` rules for what must never happen.
- The background server binds `127.0.0.1` and requires HTTP basic auth. Its password and registration are stored in files with mode 0600. If you bind `serve` to another interface with `--hostname`, set `PLASMA_PASSWORD` and treat the port as a remote shell.
- API keys from `plasma auth login` are stored in the local SQLite database under `~/.local/share/plasma`, not in config files. Protect that directory like any other credential file.
- The agent's scratch directory is `<tmpdir>/plasma-<uid>` with mode 0700.
- The CLI hands the server password to the TUI on stdin, never in argv, and removes `PLASMA_PASSWORD` from the TUI's environment. The TUI's `state.json` and `tui.log` are mode 0600, and every log line is redacted.
- A bracketed paste is stripped of control bytes, so pasted text cannot submit a prompt, approve a request or launch a workflow.
- No telemetry and no update checks. The model catalog is fetched only with `PLASMA_MODELS_FETCH`, and OTLP export happens only with `OTEL_EXPORTER_OTLP_ENDPOINT`. Only the providers and MCP servers you configure are contacted.
- `plasma skills install` never runs code from the source and skips symlinks that point outside it.
