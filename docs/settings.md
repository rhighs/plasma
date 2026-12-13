# Settings

Plasma loads TOML configuration and provider tables when it launches. The TUI reads `[tui]` from `~/.plasma/config.toml` and persists interactive UI preferences separately in `state.toml`.

| Path | Read by | Written by |
| --- | --- | --- |
| `~/.plasma/config.toml`, `<dir>/.plasma/config.toml` | `plasma` | You, `plasma init`, `plasma config set`, `/settings` (`compact at`, `[skills]`, host `[resources]`), `/connect custom`, `/mcp` |
| `~/.local/share/plasma/credentials/` | `plasma` | You, `plasma login`, `/connect`, `plasma mcp login` |
| `~/.local/state/plasma/state.toml` | `plasma` | `plasma` |
| `~/.local/share/plasma/log/tui.log` | You | `plasma` |
| `~/.local/share/plasma/store/` | `plasma` | `plasma` |

Standard XDG overrides `XDG_DATA_HOME` and `XDG_STATE_HOME` replace `~/.local/share` and `~/.local/state`. For user configuration, Plasma always prefers `~/.plasma/config.toml` when `HOME` (or `USERPROFILE` on Windows) is set, falling back to `$XDG_CONFIG_HOME/plasma/config.toml` only when `HOME` is unset.

## `config.toml`

```toml
model = "openai/gpt-5.4"                # default <provider>/<model>; PLASMA_MODEL wins
image_model = "openai/gpt-image-1"      # optional <provider>/<model> for the image tool
effort = "high"                         # reasoning level supported by the model; /effort lists options
activity = true                         # false disables the short model-written activity strip

[compaction]
buffer = 33000                          # headroom before compacting: token count or "20%"
# at = "80%"                            # alternative: compact at 50% to 95% full (takes priority over buffer)

[agents]
max_concurrent = 16                     # max concurrent subagents across sessions; unset = unlimited
# fast = "openai/gpt-5.4-mini"          # optional model for subagents spawned with model = "fast"
# strong = "openai/gpt-5.4-pro"         # optional model for subagents spawned with model = "strong"

[update]
channel = "stable"                      # release track for `plasma update`: "stable" or "dev"

[resources]
enabled = false                         # off by default; also editable live in /settings

[resources.host]
memory = "75%"                          # percentage ("10%".."95%") or size ("16GiB")
cpu = "80%"                             # percentage ("10%".."100%") or core count (4)
# max_processes = 512                   # optional process cap for the host environment

[resources.sandbox]
memory = "50%"                          # per-sandbox scheduler budget and Docker --memory cap
cpu = "50%"                             # per-sandbox scheduler budget and Docker --cpus cap
# max_processes = 256                   # optional Docker --pids-limit and scheduler cap

# [resources.command]
# memory = "4GiB"                       # optional per-command memory reservation and limit
# cpu = 2                               # optional per-command CPU reservation and limit
```

Unknown and removed keys (such as legacy `yolo`, `memory`, or `[[rule]]`) fail fast with a parse error naming the file.

`effort` sets the default reasoning level across model calls. Levels are model-specific labels (see [Providers](#providers)): if a configured label exceeds what a model supports, Plasma clamps down to the closest lower level; models without reasoning levels ignore it. Running `/effort` in the TUI overrides effort for the current session (`<provider>/<model>#<effort>`).

### Tool execution

Plasma has no tool permission system: built-in file, search, shell, web, and MCP tools execute directly without interactive approval prompts. Read-before-edit guards, atomic writes, and explicit interactive agent questions still apply.

### Web tools

`web_fetch` is built in. Requests send `Accept: text/markdown`, convert HTML to Markdown, cap output at `max_chars` (default 20,000), and wrap replies as untrusted content. `selector`, `grep` (case-insensitive regex with 2 lines of context), and `offset` slice large pages, cached for 15 minutes. `github.com` blob, issue, PR, and repo URLs fetch via `raw.githubusercontent.com` and the GitHub API (using `GITHUB_TOKEN` when present). Loopback, private, link-local, and cloud-metadata IPs are rejected after DNS resolution on every hop (up to 10 redirects, 5 MB max download).

`web_search` works out of the box through Exa's keyless hosted endpoint (`mcp.exa.ai`, free rate limit). Search queries go to that service (never page contents, and `web_fetch` never calls it). Calls return 5 results by default (max 10) with title, URL, and snippet, and never crawl pages. Export `EXA_API_KEY` for higher rate limits (`x-api-key` header, never logged), switch backends, or set `provider = "none"` to disable the tool.

```toml
[web]
allow_private = false

[web.search]
provider = "exa"
```

To use Brave instead, replace the `[web.search]` table with:

```toml
[web.search]
provider = "brave"
key_env = "BRAVE_API_KEY"
```

For SearxNG, point `url` at your instance:

```toml
[web.search]
provider = "searxng"
url = "http://localhost:8080"
```

Set `[web] allow_private = true` to let `web_fetch` reach localhost and private networks. Search providers that take a key fall back to `credentials/web-search` if the configured key variable is empty.

`[web]` loads from `~/.plasma` and project `.plasma/config.toml` layers directly (innermost wins). Startup fails on missing keys (`brave`, `tavily`), unknown providers, or `searxng` without `url`.

### Subagent concurrency, model tiers, and compaction

- `[agents] max_concurrent`: positive integer capping concurrent child sessions across all sessions (default unlimited; innermost layer wins; `0` is a startup error). Excess tasks wait FIFO in `pending` state without failing.
- `[agents] fast` and `[agents] strong`: optional `<provider>/<model>` targets resolved when a subagent spawns with `model = "fast"` or `model = "strong"` (unset tiers inherit the parent's model).
- `[compaction] buffer`: context headroom kept free before triggering compaction, specified as a token count (`30000`) or window percentage (`"20%"`, 1% to 90%). Default is `33000` (20,000 output reserve + 13,000 margin).
- `[compaction] at`: trigger threshold as a percentage of total context window (`"50%"` to `"95%"`). Overrides `buffer` when both are present. Adjusting `compact at` inside `/settings` (60, 70, 80, 85, 90, 95) writes to `config.toml` and takes effect on the next step with no restart.

### Default Docker image

`plasma config set sandbox.image myorg/dev:1.4` sets the image for new sandboxes. Check it with `plasma config get sandbox.image` or return to Plasma's maintained image with `plasma config unset sandbox.image`. Foreground `agent` calls with `isolation: "docker"` use this image too. Set `[sandbox].image` in `~/.plasma/config.toml`, not in the project or the tool call. `plasma sandbox --image <ref>` overrides it once. Existing sandboxes resume their recorded container and image. Setting a default does not pull the image; it must be available locally on the selected Docker machine or pullable there.

### Resource governor

Resource governance is orthogonal to sandboxing and disabled by default (`[resources] enabled = false`). When enabled, each execution environment (the host kernel, each `plasma sandbox`, and each `isolation: "docker"` worker) runs its own in-process scheduler (`[resources.host]` on host, `[resources.sandbox]` in sandboxes), and subagents inherit their environment's scheduler automatically.

- Toggle and adjust `resource governor`, `memory budget`, and `cpu budget` live inside `/settings` (or with `plasma config set resources.enabled true`, `resources.host.memory`, `resources.host.cpu`, `resources.sandbox.memory`, `resources.sandbox.cpu`).
- On host, `/settings` edits persist to `~/.plasma/config.toml` and take effect immediately on subsequent command admissions (disabling immediately unblocks queued commands). Inside a sandbox, `/settings` updates that sandbox's scheduler for the active session without modifying host config.
- `[resources]` is user-only in `~/.plasma/config.toml` and rejected in project `.plasma/config.toml`.
- Budgets clamp to physical machine capacity, and concurrent admissions also check live host memory/CPU pressure so independent environments cannot exhaust the machine. Foreground commands take priority over background and subagent commands; agents remain unaware unless a command is queued or terminated for exceeding its budget.

### SQLite history compatibility

Plasma does not import history from the legacy `kernel.db` SQLite file. When a data directory contains that file but no current Plasma store, Plasma refuses to initialize an empty store over it. Keep the original file unchanged and use the Plasma version that created it to open that history; do not point a newer version at the same directory to start fresh. Copy the file to a separate backup before any manual recovery attempt. A future importer should be used only after it can verify and preserve the source database.

### Updates

`plasma update [--channel stable|dev] [--check] [--source <dir>]` updates the installed binary explicitly in the foreground (Plasma never auto-updates in the background):

- `stable`: tagged `vX.Y.Z` releases (`/releases/latest`).
- `dev` (alias `latest`): rolling builds from `main` (`/releases/tags/dev`).

Channel priority: `--channel` flag, then `[update] channel` in `~/.plasma/config.toml` (also editable via `plasma config set update.channel dev`), then the active binary's build type (`-dev.` builds track `dev`, tagged builds track `stable`). Project configs cannot set `[update]`. Downloads verify SHA-256 against `checksums.txt`, codesign on macOS, and swap atomically into `$PLASMA_INSTALL_DIR/plasma` (default `~/.local/share/plasma/bin/plasma`) with a symlink at `$PLASMA_BIN_DIR/plasma` (default `~/.local/bin/plasma`, or `$PREFIX/bin/plasma` on Termux). Pass `--source <repo-dir>` to build and swap atomically from a clean local git clone.

## Project layers: `.plasma/`

Every `.plasma/` folder from `~/.plasma` down to your working directory stacks outermost first (`~/.plasma`, `~/code/.plasma`, `~/code/app/.plasma`). Run `plasma init` to generate a commented template `.plasma/config.toml` (run it in `~` for your global config). The project root is the innermost directory below `~` containing `.plasma/`, or else your working directory. Any `.plasma/` owned by another OS user (such as `/tmp/.plasma`) is skipped.

Project `.plasma/config.toml` layers apply directly, including `[mcp.<name>]` and `[web]` settings. User-only sections (`[providers]`, `[resources]`, `[sandbox]`, `[tui]`, and `[update]`) load strictly from `~/.plasma/config.toml`.

| File in layer | Merging behavior |
| --- | --- |
| `config.toml` | `model`, `effort`, and `[web]`: innermost wins (`PLASMA_MODEL` beats all). `[mcp.<name>]`: inner tables override outer tables with the same name. |
| `SYSTEM.md` | Replaces the built-in system prompt; innermost wins. |
| `APPEND.md` | Appends to the system prompt from every layer, outermost first. |
| `agents/*.md` | Custom agent types; inner files replace outer ones with the same name. |
| `skills/<name>/SKILL.md` | Project or personal skills; see [Skills](#skills). |

### `AGENTS.md` discovery

The prompt begins with the innermost `SYSTEM.md` (or built-in prompt) plus environment context. On Unix and Windows, Plasma then loads `~/.plasma/AGENTS.md` followed by each `AGENTS.md` from the canonical Git checkout root down to the session directory, outermost first (linked worktrees use their own root; outside Git, only project root and session directory are checked). Layer `APPEND.md` files load afterward, outermost first.

Each canonical `AGENTS.md` loads at most once, symlink targets must stay within their respective scope, and files share a 16 KiB UTF-8 budget (files exceeding remaining budget are skipped whole rather than truncated). Prompt files reload on every turn.

Inspect active layers and prompt contents with `plasma config` and `plasma config --prompt`.

## MCP servers

```toml
[mcp.github]                                   # streamable HTTP
url = "https://api.githubcopilot.com/mcp/"
headers = { Authorization = "Bearer ${GITHUB_TOKEN}" }

[mcp.files]                                    # stdio
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "."]
env = { LOG = "off" }
cwd = "."                                      # default: plasma launch directory
tools = ["read_text_file", "list_directory"]   # optional allowlist
timeout_s = 60                                 # per-call timeout in seconds (default 60)
enabled = true                                 # false disables an outer layer's server
```

Every server defines either `command` or `url`. Server names cannot include `__` or end with `_` (single internal underscores are fine) so `mcp__<server>__<tool>` names stay unambiguous.

In `env` and `headers`, `${NAME}` reads an environment variable (unset variables error naming the server) and `${file:PATH}` reads a trimmed secret from a regular mode-`0600` file (`~/` expands to home). `plasma mcp add` and `/mcp` automatically save entered secrets under `<data>/credentials` and write `${file:PATH}` into TOML.

Servers connect lazily: nothing starts at launch, so a session that never needs tools spawns no MCP processes and exits at once. They connect in the background when a turn first runs, when `/mcp` opens, or on an explicit connect (shared across sessions in the process; first turns wait up to 10 s, subsequent turns up to 2 s). `plasma ask` skips MCP unless you pass `--mcp`. When tools join or leave between turns, the next request includes a brief synthetic notice naming the changes. Plasma negotiates MCP `2026-07-28` first and falls back to `initialize` revisions (`2025-11-25`, `2025-06-18`, `2025-03-26`); `plasma doctor` shows negotiated versions, tool counts, and prompt token costs. Resources, prompts, sampling, roots, elicitation, and tasks are unsupported.

Remote servers returning HTTP `401` with `WWW-Authenticate` appear as `needs auth`. Run `plasma mcp login <name>` (or press `l` in `/mcp`) for OAuth PKCE discovery, dynamic client registration, and loopback browser callback. Tokens bind to the exact endpoint URL and resource, store under `<data>/credentials/mcp-oauth-<name>.toml` (`0600`), and refresh automatically. Run `plasma mcp logout <name>` (or `x` in `/mcp`) to clear tokens. Servers with an explicit `Authorization` header skip OAuth.

Inside the TUI, `/mcp` manages servers live:

- `enter` connects or disconnects a server immediately (disconnecting stops its stdio process and removes its tools on the next turn).
- `a` adds a server, `e` edits, `d` deletes (`y` confirms), `l` starts OAuth login, `x` logs out, and `r` reloads config.
- When no servers are configured, `/mcp` offers the add action directly.

### Memory via MCP

Plasma has no built-in memory system. Connect external memory servers (such as Superaligned or any other MCP memory service) as ordinary `[mcp.<name>]` entries and use `tools` to expose only the operations you want so prompt token cost stays low:

```toml
[mcp.memory]
url = "https://memory.example.com/mcp"
headers = { Authorization = "Bearer ${MEMORY_API_KEY}" }
tools = ["search_memory", "save_memory"]
```

Stdio memory servers work the same way with `command` and `args`. Inspect a server's tool count and prompt token cost with `plasma doctor` or `/mcp`.

## Providers

Built-in presets compiled into `plasma`: `anthropic` (Claude Pro/Max OAuth or API key), `chatgpt` (subscription OAuth), `google-ai-ultra` (Google AI Ultra plan OAuth; see below), `openai`, `google` (Google Gemini API via `GEMINI_API_KEY`, `GOOGLE_GENERATIVE_AI_API_KEY`, or `GOOGLE_API_KEY`), `openrouter`, `opencode`, `opencode-go`, `deepseek`, `groq`, `mistral`, `xai`, `together`, `cerebras`, `fireworks`, `ollama` (`localhost:11434`), `lmstudio` (`localhost:1234`), and `openai-compatible` (`localhost:8000`).

Add custom OpenAI-, Anthropic-, or Gemini-compatible gateways or override preset fields under `[providers.<name>]` in `~/.plasma/config.toml` (or interactively with `/connect custom`):

```toml
# ~/.plasma/config.toml
[providers.together]
wire = "openai-chat"                    # "openai-chat", "openai-responses", "anthropic", "gemini", or "google-interactions"
base_url = "https://api.together.xyz/v1"
auth = { env = "TOGETHER_API_KEY" }     # optional header = "api-key"
headers = {}
style = "default"                       # "default", "openai", or "openrouter"
discovery = "auto"                      # "auto", "litellm", or "none"

[[providers.together.models]]
id = "meta-llama/Llama-3.3-70B-Instruct-Turbo"
price = { input = 0.88, output = 0.88 } # USD per million tokens; also cache_read, cache_write (default 0)
max_output = 16384                      # optional output token cap
context = 131072                        # optional context window
efforts = ["none", "low", "high", "xhigh"]  # optional supported effort labels
default = "high"                        # optional default effort (must appear in efforts)
mandatory = false                       # true if reasoning cannot be disabled
reasoning = false                       # disable effort (no reasoning effort is sent)
effort = "high"                         # legacy ladder up to this level
wire = "openai-responses"               # optional per-model wire override
```

For Claude models behind a gateway that also serves Anthropic's `/v1/messages` (Varco, LiteLLM), prefer `wire = "anthropic"`. It sends prompt-cache breakpoints, replays signed and redacted thinking, accepts every effort level, and reports cache reads and writes. `openai-chat` cannot carry `cache_control`, caps Claude effort at `high`, and relies on the gateway's `thinking_blocks` extension for thinking signatures:

```toml
[providers.varco]
wire = "anthropic"
base_url = "https://varco.superaligned.cloud/v1"
```

To keep other models on chat, leave the provider on `openai-chat` and pin only Claude models with `[[providers.varco.models]]` entries that set `id = "claude-opus-5-5"` and `wire = "anthropic"`.

Preset overrides merge field by field; brand-new provider names require `wire` and `base_url`. Project `.plasma/config.toml` files cannot define `[providers]` so cloned repositories cannot redirect API keys.

`openai-chat` providers pointing at `https://api.openai.com` automatically select `style = "openai"` (all other origins default to `"default"` unless overridden). Built-in `openai` and `chatgpt` use `openai-responses`; ChatGPT subscription calls omit `max_output_tokens`.

| Wire | Output limit field |
| --- | --- |
| `openai-chat` (`style = "openai"`) | `max_completion_tokens` (includes reasoning tokens) |
| `openai-chat` (`style = "default"` or `"openrouter"`) | `max_tokens` |
| `openai-responses` | `max_output_tokens` |
| `anthropic` | `max_tokens` (always sent) |
| `gemini` | `generationConfig.maxOutputTokens` |
| `google-interactions` | `generation_config.max_output_tokens` |

### Reasoning levels and automatic Responses routing

Effort labels (`[a-z0-9_-]`, max 32 chars; `off` aliases `none`) resolve in this order:

1. `[[providers.<name>.models]]` in `~/.plasma/config.toml`.
2. Background provider discovery cached 24 hours in `~/.local/share/plasma/discovery/<provider>.json` (OpenRouter `reasoning.supported_efforts`, ChatGPT `supported_reasoning_levels`, or LiteLLM `/model/info` auto-detected on custom hosts with a 5 s timeout). Startup loads saved discovery data, which remains usable while stale data refreshes in the background; discovery never blocks requests. Set `discovery = "litellm"` or `"none"` to override.
3. Built-in prefix table (GPT-5/6, o-series, gpt-oss, Claude, Gemini 2.5/3/3.1/3.8/4, Grok 4.6/4.7, DeepSeek V4). Unknown models receive no effort parameter or output cap.

On non-OpenRouter `openai-chat` gateways, models matching `gpt-*`, `o1*`, `o3*`, or `o4*` (excluding `gpt-oss*`) route to `/responses` automatically so reasoning summaries work out of the box. If `/responses` returns `404`, `405`, or an unsupported-endpoint `400`, Plasma retries once on `/chat/completions` and stays on chat for the remainder of the process. Set `wire` on a model entry to pin either endpoint explicitly.

Credentials resolve from the configured env var first, then `~/.local/share/plasma/credentials/<provider>` (mode `0600`, never logged). `plasma login chatgpt` / `/connect chatgpt` writes `credentials/chatgpt.toml`; `/connect <provider> <key>` saves `credentials/<provider>`; `plasma doctor` prints provider sources, wires, URLs, and credential status. When exposing providers with `plasma serve`, `PLASMA_GATEWAY_KEY` sets the gateway API key without passing `--key` on the command line (see [Gateway](serve.md)).

### Google AI Ultra plan

`google-ai-ultra` uses a Google AI Ultra subscription instead of a Gemini API key, the same way Pi does: Google sign-in with the `generative-language.peruserquota` scope, requests to `POST /v1beta/interactions:createPerUserQuota` (the Interactions API, `wire = "google-interactions"`), and a DPoP key bound to this machine for token refresh. Google only lets approved apps use the plan, so you supply your own approved `Desktop app` OAuth client (see [Use your Google AI plan in other apps](https://aistudio.google.com/docs/google-ai-plan-in-other-apps)).

Getting a client, as of December 2026:

1. Google runs this as a 30-day pilot through January 9, 2027, open only to the apps it lists (Amp, fx, Hermes Agent, omp, OpenClaw, OpenCode, Pi). Plasma is not on that list. Google warns that using the plan in unlisted apps "may result in permanent loss of access to this feature", so don't sign in until Google has approved your client.
2. Google has no public application form yet. Developers ask in the [Gemini API forum](https://discuss.ai.google.dev/c/gemini-api/4).
3. If Google approves you, create a `Desktop app` OAuth client in the [Google Cloud console](https://console.cloud.google.com/auth/clients), using the Google Cloud project Google approved, and ask Google to allow the `https://www.googleapis.com/auth/generative-language.peruserquota` scope and the `interactions:createPerUserQuota` method for it. Never reuse another app's client ID or secret.
4. Sign in with a personal `@gmail.com` account that pays for its own Google AI Ultra plan. Workspace or Education accounts, family members on a shared plan, and Google AI Pro or Plus don't qualify. You must be 18 or older, with your age verified, and in a supported region.

Then add the client:

```toml
# ~/.plasma/config.toml
[providers.google-ai-ultra]
oauth = { client_id = "...apps.googleusercontent.com", client_secret = "GOCSPX-..." }
```

Then run `plasma login google-ai-ultra` or `/connect google-ai-ultra`, sign in in the browser (or paste the final redirect URL), and pick a model such as `google-ai-ultra/gemini-4-hydrogen`. The sign-in, refresh token and DPoP key are saved to `credentials/google-ai-ultra.toml` (mode `0600`); `plasma logout google-ai-ultra` removes them. Usage counts against the plan's allowance, so it shows no cost. Errors name the cause: an allowance that ran out (with its reset time), a model not on the plan, an ineligible account, or a sign-in that needs renewing. Requests on the plan fall under Google's [Unpaid Services terms](https://ai.google.dev/gemini-api/terms#unpaid-services).

## Skills

Plasma loads Claude Code-compatible skill directories from both `~/.plasma` and `~/.claude` roots so one install works across both tools. A skill is a folder containing `SKILL.md` directly one level inside a skill root. Symlinks follow once per canonical target; directories named `synced` (any case) are skipped. Additions and edits take effect on next invocation with no restart.

Scans read regular files up to 1 MiB and enforce safety ceilings (20,000 entries, 4,000 files, 16 MiB total, skipping individual directories with over 5,000 entries). Personal skills, personal commands, and plugins scan ahead of project layers so large repos cannot exhaust scan budgets.

| Source | Locations |
| --- | --- |
| Personal skills | `~/.plasma/skills/<name>/`, `~/.claude/skills/<name>/` |
| Project skills | `.plasma/skills/<name>/`, `.claude/skills/<name>/` from the session directory up to the repo root, nearest first (never `~`) |
| Commands | `commands/<name>.md` under personal and project roots; subfolders become prefixes (`commands/deploy/prod.md` -> `/deploy:prod`) |
| Plugins | `~/.plasma/plugins/<plugin>/` and installed Claude Code plugins read from `~/.claude/plugins/installed_plugins.json` (respecting `enabledPlugins` in `~/.claude/settings.json`) |

Higher rows and earlier roots win name collisions (`~/.plasma` beats `~/.claude`; personal beats project; skills beat commands; built-in `/review` and `/init` always win).

Plugins read their name from `.claude-plugin/plugin.json` or folder name and namespace entries as `/<plugin>:<name>` (plus bare `/<name>` when unclaimed). Any skill directory holding `commands/`, `agents/`, or `skills/` behaves as a plugin: `~/.plasma/skills/toolkit` exposes `/toolkit`, `/toolkit:brainstorm`, and `/brainstorm`. Plugin `agents/*.md` register as `<plugin>:<agent>`.

Invoke a skill with `/name args` at the start of a message (case-insensitive). Frontmatter begins with `---` on line 1:

| Field | Effect |
| --- | --- |
| `name`, `description` | Command name and summary (defaults to first body line). |
| `when_to_use` | Appended to the description shown to the model. |
| `argument-hint` | Completion and `/skills` hint text. |
| `arguments` | Positional argument names (list or whitespace string). |
| `disable-model-invocation` | `true` hides the skill from the model and the `skill` tool. |
| `user-invocable` | `false` hides from `/` completion while keeping it loadable by the model. |
| `model`, `effort` | Overrides model (`<provider>/<model>`) and reasoning effort for the turn. |
| `uses` | Plasma-only: expands dependency skills first. |

Booleans accept `true`/`false`, `yes`/`no`, `on`/`off`, `1`/`0`. Unrecognized fields (`allowed-tools`, `disallowed-tools`, `context`, `hooks`, `paths`, `shell`, `metadata`, `license`, `compatibility`) are ignored cleanly.

Template expansion runs in a single pass on the raw file so user arguments never inject placeholders or commands:

- `$ARGUMENTS` (full text), `$ARGUMENTS[N]` / `$N` (0-indexed shell-split words), and named entries from `arguments` (`\$1` escapes literally). If no placeholder consumes arguments, `ARGUMENTS: <text>` appends at the end.
- `${CLAUDE_SKILL_DIR}` / `${PLASMA_SKILL_DIR}`, `${CLAUDE_SESSION_ID}`, `${CLAUDE_PROJECT_DIR}`, and `${CLAUDE_PLUGIN_ROOT}` (plugins).
- `@./file` inlines local files inside the skill directory; `@other-skill` inlines another skill.
- `` !`cmd` `` and fenced ```` ```! ```` blocks run non-interactively in the session directory (merged stderr, 2-minute timeout) and substitute stdout. Arguments are shell-quoted for their context; commands with unparsable quoting, `#`, `$'...'`, `$(...)`, backticks, heredocs, `${...}`, or secondary parsers (`eval`, `sh -c`, `ssh`) restrict arguments to plain safe characters (`[A-Za-z0-9_.:/@%+=,-~]`). Exit `1` counts as success for `grep`, `find`, `diff`, and `git diff`.

```toml
[skills]
enabled = true    # disable skill commands and loading when false
model = true      # expose the `skill` tool so the model can load skills itself
```

Both flags toggle live inside `/settings`. With `model = true`, the `skill` tool receives up to 1% of the context window for skill listings (up to 1,536 chars per entry; built-in `/review` and `/init` are excluded). When no skills qualify, the tool is omitted completely. See [skill invocations](tui-interfaces.md#skill-invocations). Nested package folders below the current session directory are not scanned.

## Agents

Custom agent definitions are Markdown files with frontmatter (`name`, `description`, `tools`, `model`) placed in `agents/` within any `.plasma` layer or plugin (`<plugin>:<agent>`). Claude Code tool names (`Bash`, `WebFetch`) map automatically to Plasma tool names, and `disallowedTools` subtracts from `tools` (scoped entries like `Bash(rm *)` remove the whole tool; `mcp__server` removes that server's tools). Invoke custom agents via `@name` in a prompt or let the model spawn them with `agent(agent: "<name>", ...)`.

## `[tui]`

The TUI reads `[tui]` from `~/.plasma/config.toml` at startup and never writes to it (`crates/plasma-tui/src/config.rs`). Setting `PLASMA_CLI_CONFIG_CONTENT` overrides the file contents. Project `.plasma/config.toml` files never override `[tui]`.

```toml
[tui.terminal]
screen = "inline"
title = true

[tui.session]
thinking = "hide"

[tui.keybinds]
"session.list" = "ctrl+y"
```

Missing files or tables fall back silently to defaults; unreadable or malformed `[tui]` blocks print and log `plasma-tui: <path>: <error>; using defaults` and continue with defaults.

### Supported `[tui]` keys

| Key under `[tui]` | Behavior |
| --- | --- |
| `subagent_rows` | Maximum height of the subagent list below the prompt, in rows. Defaults to `10`. Use `"fit"` to show the whole list when the terminal has room, or set a positive integer. Also editable in `/settings`. |
| `keybinds.<id>` | Rebinds any ID in the [cheatsheet](cheatsheet.md#rebindable-keys); `"none"` or `false` unbinds. |
| `keybinds.leader` | Prefix for `<leader>` sequences. Must be a `ctrl+` chord; defaults to `ctrl+x`. |
| `theme.name` | Accepted for compatibility and mapped to the single Console palette (see [themes](themes.md)). |
| `session.thinking` | `show` (default) or `hide` for newly opened sessions (`ctrl+x t` toggles per session). |
| `terminal.title` | `true` updates terminal title (`plasma`, `plasma · input needed`) for multiplexers like tmux. Default `false`. |
| `terminal.screen` | `fullscreen` (default alternate screen) or `inline` (viewport beneath native scrollback). Overridden by `--inline` or the **Screen** row in `/settings`. |
| `terminal.kitty_keyboard` | `false` disables probing/requesting Kitty keyboard protocol. Default `true`. |

Unrecognized keys under `[tui]` and `[tui.keybinds]` parse without errors and have no effect.

## `state.toml`

Interactive client preferences persist separately in `$XDG_STATE_HOME/plasma/state.toml` (default `$HOME/.local/state/plasma/state.toml`, written atomically with mode `0600` without following symlinks). Missing or unreadable files fall back cleanly to `config.toml` and defaults.

Its versioned envelope (`version = 1`) stores `preferences.settings`, updated by `/settings`:

- `screen`: `fullscreen` or `inline` (overrides `[tui.terminal] screen`; CLI flags still win).
- `thinking`: default reasoning visibility for new sessions (overrides `[tui.session] thinking`).
- `theme`: color tier (`auto`, `truecolor`, `256`, `16`, or `mono`; `auto` uses [color-tier detection](themes.md#color-tier)).
- `subagent_rows`: `"fit"` or a positive integer. An edit in `/settings` takes effect immediately and overrides `[tui] subagent_rows` on later starts.
- `tools`: `compact` (default) or `full`. See [terminal interface](tui-interfaces.md).

`/settings` displays editable preferences first, followed by read-only active session metadata (model, effort, goal, agent, local reasoning toggle, directory, git branch, configured default model, and keybindings).

## Logs

Client diagnostics write to `$XDG_DATA_HOME/plasma/log/tui.log` (default `$HOME/.local/share/plasma/log/tui.log`, directory `0700`, file `0600`). Lines redact credentials (such as `Authorization` headers) before writing, rotate once at 2 MiB to `tui.log.1`, and omit transcript text unless `PLASMA_LOG_TRANSCRIPT=1` (or `true`). On a panic, Plasma restores terminal state before printing the log path.
