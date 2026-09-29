# supercode

A lean, TUI-first coding agent: the OpenCode v2 runtime, its local server, and its terminal UI — nothing else.

It is an internal fork of [OpenCode v2](https://github.com/anomalyco/opencode). The desktop and web apps, hosted services, installers, auto-updater, localization and upstream repository automation are gone; the TUI is the product. See [docs/upstream.md](docs/upstream.md) for what was removed and how upstream changes are evaluated.

## Screenshots

| | |
|---|---|
| ![Home](docs/screenshots/home-dark.png) | ![Session](docs/screenshots/workflow-inline.png) |
| Home: the prompt stays at the bottom, with feature examples above it | A session: one-line tool cells, the Ultra result and the agent list |
| ![Workflow graph](docs/screenshots/workflow-graph.png) | ![Commands](docs/screenshots/slash-popup.png) |
| `/workflow status`: the interactive pipeline graph | `/` lists commands with their kind |
| ![Settings](docs/screenshots/settings-general.png) | ![Model picker](docs/screenshots/model-picker.png) |
| `/settings` (or `<leader>,`) | Pickers open as bottom sheets |
| ![Session](docs/screenshots/session-dark.png) | ![Brightened](docs/screenshots/home-brightened.png) |
| Tool cells in the default `darkened` theme | The `brightened` theme |

The screenshots are taken from the real binary against a mock provider, in the default `darkened` theme unless a caption names another theme.

## Themes

`darkened` is the default theme and `brightened` is its light counterpart. supercode also ships a collection of popular themes, with colors taken from each theme's upstream palette: Catppuccin (Mocha, Macchiato, Frappé, Latte), Tokyo Night (Night, Storm, Day), Dracula, Nord, Gruvbox (Dark, Light), Rosé Pine (Main, Moon, Dawn), One Dark and One Light, Solarized (Dark, Light), Kanagawa Wave, Everforest (Dark, Light), GitHub (Dark, Light), Monokai, Ayu (Dark, Mirage, Light), Night Owl and Nightfox. Pick one under `/settings` → Appearance → Theme, or set `theme.name` in `~/.config/supercode/cli.json`. [docs/themes.md](docs/themes.md) lists the ids and upstream sources, and [docs/settings.md](docs/settings.md#themes) covers custom theme files.

| | |
|---|---|
| ![Catppuccin Mocha](docs/screenshots/session-catppuccin-mocha.png) | ![Tokyo Night](docs/screenshots/session-tokyo-night.png) |
| `catppuccin-mocha` | `tokyo-night` |
| ![Gruvbox Dark](docs/screenshots/session-gruvbox-dark.png) | ![Rosé Pine Dawn](docs/screenshots/session-rose-pine-dawn.png) |
| `gruvbox-dark` | `rose-pine-dawn` |
| ![GitHub Light](docs/screenshots/home-github-light.png) | ![Brightened session](docs/screenshots/session-brightened.png) |
| `github-light` | `brightened` |

## Install

Requires [Bun](https://bun.sh) 1.4.2+ (the version is pinned in `package.json`).

```sh
git clone <this repo> supercode && cd supercode
./install.sh
```

`install.sh` installs dependencies, builds the `supercode` binary for your machine, and links it to `~/.local/bin/supercode`. Rebuild after pulling with `bun run build`; every build gets its own version (`0.1.0+<commit>`), so the next `supercode` launch replaces the background server still running the previous build. Remove the link with `bun run unlink` (data stays in `~/.local/share/supercode`).

The installed binary (channel `stable`) and source runs (`bun run dev`, channel `local`) keep separate databases, background servers and ports, so you can work on supercode with supercode.

No account, hosted service or network access is needed beyond the model providers you configure. Nothing contacts Anomaly/OpenCode infrastructure: there are no update checks and no telemetry. OTLP export happens only if you set `OTEL_EXPORTER_OTLP_ENDPOINT`; the models.dev catalog is refreshed only if you set `SUPERCODE_MODELS_FETCH=1` (a bundled snapshot is used otherwise).

## Run

```sh
supercode                  # TUI in the current directory
supercode path/to/project  # TUI in another directory
supercode -c               # continue the last session
supercode run "prompt"     # one headless run
supercode serve            # API server only
```

Configuration uses the OpenCode format under supercode names: project `supercode.json` / `supercode.jsonc` and `.supercode/` directories, global config in `~/.config/supercode`, data in `~/.local/share/supercode`. OpenCode's `opencode.json`, `.opencode/` and `~/.config/opencode` are not read, so an installed upstream `opencode` keeps its own config and database. To carry an OpenCode config over, copy it: `cp ~/.config/opencode/opencode.json ~/.config/supercode/supercode.json`.

## Terminal notes

TUI settings live in `~/.config/supercode/cli.json` and on the settings page (`/settings` or `<leader>,`); see [docs/settings.md](docs/settings.md).

- **Clipboard.** Locally, copies go to the system clipboard. Over SSH, or when no system clipboard is reachable, the TUI can only send an OSC 52 sequence to the terminal, which never acknowledges it. The TUI says "Copied" only when the system clipboard was written or the terminal reported OSC 52 support; otherwise it shows a warning. In tmux, forward OSC 52 with `set -g set-clipboard on`. In browser terminals that drop OSC 52, `"mouse": false` hands selection back to the terminal.
- **Newlines.** Enter submits. Ctrl+J and Alt+Enter always insert a newline; Shift+Enter and Ctrl+Enter do so where the terminal reports them, through the Kitty keyboard protocol or xterm's modifyOtherKeys. Terminals that send a bare Enter for Shift+Enter (GNOME Terminal/VTE, Terminal.app, tmux without extended keys) submit instead; in tmux 3.2+ run `set -s extended-keys on`. Rebind with `keybinds` `input.submit` / `input.newline`.
- **Kitty keyboard protocol.** Requested by default. If a terminal accepts it but then misreports keys (for example Shift+Enter submitting), set `"terminal": { "kitty_keyboard": false }` or use Settings → Kitty keyboard. The change applies immediately; the modifyOtherKeys fallback is negotiated at the next start.

## Long sessions

The transcript loads recent history first and pages older messages in on demand. `/search` (`<leader>f`; the leader is Ctrl+X) searches prompts, replies and tool output across the whole session, marks the match in the transcript, and F3 / Shift+F3 step through matches after the dialog closes. `/timeline` (`<leader>g`) lists every prompt, and `<leader>[` / `<leader>]` jump to the previous or next prompt.

## Working in a session

- **One agent, always autonomous.** There is no build/plan split and no approval mode. The agent never waits on a permission prompt: every rule that would `ask` runs as `allow`, while `deny` rules still apply, so read-only subagents stay read-only. The prompt footer shows `◆ auto`. An old `"permission_mode"` key in config is ignored.
- **Esc** stops whatever is running — generation, a tool, a foreground subagent, a retry wait, a pending question — and leaves the session idle and ready for the next prompt. Pressing it again is harmless.
- **`/context`** breaks the next request down by category (system, instructions, skills, tools, MCP, conversation, tool results).
- **`/goal set <text>`** keeps a goal in the instructions; `/goal accept <criterion>` adds acceptance criteria that tasks record evidence against. Only you complete it (`/goal done`). Automatic continuation is off unless `goal.auto_continue` is set.
- **`/workflow`** runs code-first workflows from `.supercode/workflows/*.ts`, including the built-in **Ultra** (plan → parallel explore → implement → verify → fix → review → acceptance). Runs persist: Esc pauses, `/workflow resume` continues after a restart, `/workflow retry` resumes from the failed step. **`/tasks`** opens any subagent, workflow task or teammate. See [docs/workflows.md](docs/workflows.md) for workflows, tasks, the mailbox, worktree isolation, teams and hooks.
- **Retry now** (`<leader>Shift+R`) skips a long provider retry backoff.
- **Undo/redo** (`/undo`, `<leader>u` / `<leader>r`) never overwrite files edited after the turn; kept files are listed in the revert banner.

## Skills and commands

supercode reads [Agent Skills](https://agentskills.io) (`SKILL.md`) from its own directories and from the places other agents and [`npx skills`](https://github.com/vercel-labs/skills) install them: `~/.agents/skills`, `<project>/.agents/skills`, `~/.config/agents/skills`, `~/.config/opencode/skill(s)` and `<project>/.opencode/skill(s)`. OpenCode commands in `~/.config/opencode/command(s)` and `<project>/.opencode/command(s)` load too. Project skills beat global ones, and supercode's own directories beat other agents' at the same scope; new skills are picked up without a restart.

```bash
supercode skills install vercel-labs/agent-skills --skill frontend-design   # ./.agents/skills
supercode skills install owner/repo#v1 -g                                    # ~/.agents/skills
supercode skills install ./my-skills -y                                      # every skill found
supercode skills list
supercode skills remove frontend-design [-g]
```

`install` (alias `add`) discovers skills the way `npx skills add` does, never runs code from the source, and writes the same `skills-lock.json` / `~/.agents/.skill-lock.json` entries, so `npx skills list/update` keep working. Claude Code skills, commands, plugins and MCP servers load only when enabled under Settings → Agent → Claude Code (`"compat": { "claude": { "skills": true, "mcp": true } }`). See [docs/skills.md](docs/skills.md).

## Local models and storage

- LM Studio, Ollama and vLLM are discovered only when config names them, e.g. `"provider": { "ollama": {} }`; other OpenAI-compatible providers on localhost list their models automatically.
- One server owns a data directory at a time. A second `supercode serve` against the same data fails with a clear message instead of sharing the database.
- `supercode db vacuum` reclaims database space when no server is running; `supercode session prune --older-than <days> [--archived] [--dry-run]` deletes old sessions explicitly; `supercode session rename <id> <title>` renames one. Snapshot repositories used for undo are pruned past a retention window automatically.

## Architecture

```
TUI (packages/tui)  ──  client (packages/client)  ──HTTP/SSE──  server (packages/server)  ──  core (packages/core)
```

The TUI is a client; the server owns sessions and runtime state; core holds sessions, agents, tools, permissions, MCP, providers and storage. See [docs/architecture.md](docs/architecture.md).

## Develop

```sh
bun install
bun run dev              # CLI + TUI from source
bun run dev:vite         # TUI with hot reload
bun run check            # lint + typecheck
cd packages/core && bun run test   # tests run per package, never from the root
```

Repository conventions for humans and agents are in [AGENTS.md](AGENTS.md). `script/smoke/tui-smoke.sh` and `script/smoke/workflow-smoke.sh` (with `SUPERCODE_BIN=packages/cli/dist/supercode`) drive the real binary in tmux against a mock provider. Benchmarks and their baselines are in [docs/benchmarks.md](docs/benchmarks.md); upstream issues mined for this fork and their status are in [docs/issues.md](docs/issues.md).

## What was removed on purpose

Desktop (Electron) and web apps, the shared web UI, Console/Enterprise/Stats hosted products, the marketing site and Storybook, the embedding SDK and Cloudflare workerd runtime, the ACP editor protocol, npm/Homebrew/AUR/Nix/Docker/curl distribution and the auto-updater, translated READMEs, GitHub issue/PR bots, and the OpenCode Console provider. Details: [docs/upstream.md](docs/upstream.md).
