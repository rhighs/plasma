# Architecture

`plasma` ships as one standalone binary. Whether you open the interactive TUI or run a one-shot command (`plasma run` / `plasma ask`), everything executes in-process against the kernel and persists each session to an append-only JSONL file under `store/sessions/`. There is no background daemon, local HTTP server, or SQLite database, and multiple terminals can run side by side.

```mermaid
flowchart LR
    CLI[plasma] --> TUI[Terminal UI]
    CLI --> Run[run / ask]
    CLI --> ACP[ACP v2 stdio]
    TUI --> Kernel
    Run --> Kernel
    ACP --> Kernel
    Kernel --> Store[(store/*.jsonl)]
    Kernel --> Tools[Providers and tools]
```

| Crate | Responsibility |
| --- | --- |
| `plasma-store` | Per-session append-only JSONL event logs (`store/sessions/<id>.jsonl`), lazy in-memory projections, compact catalog (`store/index.json`), and short per-write/per-session file locks. |
| `plasma-provider` | Wire adapters for Anthropic Messages, Google Gemini (`generateContent`), OpenAI Chat Completions, and OpenAI Responses, built-in presets, `[providers.<name>]` loading, API keys, and ChatGPT / Anthropic OAuth. |
| `plasma-mcp` | Native MCP client for stdio and streamable HTTP servers (MCP `2026-07-28`, falling back to `initialize` revisions `2025-11-25` through `2025-03-26`), exposing tools as `mcp__<server>__<tool>`. |
| `plasma-tools` | Built-in `read`, `write`, `edit`, `glob`, `grep`, `shell` (with optional `cwd`), `question`, `web_fetch`, and `web_search` (keyless Exa unless `[web.search]` sets another provider or `none`). |
| `plasma-kernel` | Sessions, prompt admission, step execution, crash/restart recovery, system prompt assembly, skills, compaction, subagents, and background task orchestration. |
| `plasma-acp` | Foreground Agent Client Protocol (ACP v2) stdio server bridging ACP v2 session lifecycle and updates onto `plasma-kernel`. See [ACP](acp.md). |
| `plasma-cli` | The `plasma` entrypoint: config loading, interactive launch, `run`/`ask`/`acp`, `doctor`, `mcp`, `login`, `update`, and utility subcommands. |
| `plasma-protocol` | Shared request, response, and event types across the in-process kernel boundary. |
| `plasma-tui-core` | Pure `AppState` reducer (`Msg`, `Effect`) with zero I/O. |
| `plasma-tui` | Terminal lifecycle, keyboard input, layout, rendering, background shell viewer, host telemetry sampling, and diagnostic logging. |

`plasma-tui-core` stays purely functional. `plasma-tui` drives it through direct in-process calls and event channels.

## Store compatibility

Dev-era root-level `events.jsonl` remains readable in read-only mode. A writable open migrates its events into the current session and metadata logs, and keeps the original file as a backup. If migration is interrupted before its index is written, the next writable open resumes without duplicating already-copied events; a torn trailing target line is handled with the store's normal partial-line recovery. Old sessions without `model_scoped` keep using the saved global model selection, then the configured model. If neither exists, Plasma leaves the sessions unpinned and starts without requiring a model.

There is no scheduled removal of these compatibility paths. Any future removal requires a deprecation announcement and at least one full released version of continued support after that announcement.

Config layers stack from `~/.plasma` down through every `.plasma/` directory to your current working directory. User-level `[providers.<name>]` and `[tui]` live in `~/.plasma/config.toml` (the TUI never edits `[tui]`, while `/settings` `compact at` / `[skills]`, `/connect custom`, and `/mcp` update their own tables in `~/.plasma/config.toml`), and runtime data lives under `~/.local/share/plasma`. See [settings](settings.md).

## Providers (Rust)

`crates/plasma-provider` implements inference with no dependency on the kernel or session store.

- **Uniform streaming model**: One request struct (`ModelRequest`: system prompt, messages containing text, reasoning, tool calls, and tool results, JSON Schema tool definitions, output cap, reasoning effort) feeds a stream of typed `Delta` events (text, reasoning, signature, tool start/args/end, single `Usage`, single `Finish`). Streams terminate after `Finish` or their first typed `Error`, and tool `idx` reflects call order consistently across wires.
- **Four wires**: Anthropic Messages (`anthropic`), Google Gemini (`gemini` via `/models/<model>:streamGenerateContent?alt=sse` and `x-goog-api-key`), OpenAI Chat Completions (`openai-chat`), and OpenAI Responses (`openai-responses`). An `idle` timeout guards both response headers and gaps between chunks.
- **Reasoning & prompt caching**: `history::request` replays stored reasoning blocks only to the exact model that generated them, preventing encrypted or signed blocks from leaking across models. OpenAI Responses sends `store: false`, requests `reasoning.encrypted_content`, and replays each step's encrypted reasoning across tool calls within the turn. Gemini replays `thought` blocks and `thoughtSignature` metadata on reasoning, text, and `functionCall` parts (injecting Google's `skip_thought_signature_validator` fallback when switching onto Gemini 3/4 with unsigned tool history), normalizes tool schemas for `parametersJsonSchema`, and maps effort levels to `thinkingLevel` (Gemini 3/4) or `thinkingBudget` (Gemini 2.5). OpenAI Responses and first-party OpenAI Chat attach a per-session `prompt_cache_key`; Anthropic marks up to 4 ephemeral cache breakpoints across tools, system prompt, and the last two user messages.
- **Chat Completions continuity**: Stored tool calls preserve `extra_content` verbatim for the originating model. When no user message follows the latest assistant step, Chat Completions replays `reasoning_content` (and every assistant step of the current turn for DeepSeek with tools) so reasoning models continue their plan across tool calls without re-planning every step; older turns omit it.
- **Built-in presets and custom gateways**: Seventeen compiled-in presets (`anthropic`, `chatgpt`, `openai`, `google`, `openrouter`, `opencode`, `opencode-go`, `deepseek`, `groq`, `mistral`, `xai`, `together`, `cerebras`, `fireworks`, `ollama`, `lmstudio`, and `openai-compatible` at `localhost:8000`) stay dormant until configured or connected. Custom gateways and preset overrides go in `~/.plasma/config.toml` (or `/connect custom`):

  ```toml
  [providers.together]
  wire = "openai-chat"            # or "openai-responses"
  base_url = "https://api.together.xyz/v1"
  auth = { env = "TOGETHER_API_KEY" }   # optional; `header = "api-key"` overrides default auth header

  [providers.together.headers]
  x-team = "core"

  [[providers.together.models]]
  id = "meta-llama/Llama-3.3-70B-Instruct-Turbo"
  price = { input = 0.88, output = 0.88 }   # USD per million tokens
  ```

- **Credentials**: Keys resolve from the provider's env var first, then `<cred_dir>/<provider>`, and are never logged. `Auth::ChatGpt` and Anthropic subscription OAuth store OAuth tokens in `<cred_dir>/chatgpt.toml` and `<cred_dir>/anthropic.toml` (mode `0600`) and refresh on demand.
- **Command-login API compatibility**: Keep `plasma_protocol::Client`'s public `connect_command` and `command_status` methods, their backend methods, and `CommandAttempt` response type; removing them would break Rust callers. The current local integrations catalog advertises OAuth, key, and custom methods only, and the local kernel does not implement command login. These retained methods are not a supported local login flow. See `crates/plasma-protocol/src/client.rs` for the public API and `crates/plasma-kernel/src/local/login.rs` for the catalog.

## Step loop (Rust)

A turn runs from prompt admission until the session returns to idle. One step equals one logical model call (`crates/plasma-kernel/src/turn.rs`).

- **Output cap and effort**: Each call applies `Provider::tune` using configured `effort` clamped to the model's supported `Levels` (from `[[providers.<name>.models]]`, cached provider discovery, or the built-in family table). OpenAI Responses maps these to `max_output_tokens` and `reasoning.effort`; chat providers use `reasoning_effort` (or `reasoning.effort` on OpenRouter).
- **Tool concurrency**: Consecutive read-only or external calls (`read`, `glob`, `grep`, `web_fetch`, `web_search`, MCP, foreground `agent`) execute concurrently, up to 10 at once, while preserving original call order in results. `shell`, `write`, and `edit` execute serially by themselves so filesystem mutations never overlap. Interrupting cancels all in-flight calls and marks remaining step calls `interrupted`.
- **Retries**: Retryable failures (HTTP 408, 409, 429, 500, 502, 503, 504, 520-524, 529, stream-level overload/rate-limit/server errors, transport errors, truncated streams) retry up to 8 times with exponential backoff from 2 s up to 30 s (honoring `Retry-After` up to 5 minutes; longer delays fail immediately). Request-construction bugs such as invalid headers never retry. Because parts persist and tools execute only after a step finishes cleanly, retries discard partial streamed UI output and replay the whole request. Each backoff emits `step.retrying` (`session.status` `retry`), shown as `retrying in Ns · attempt n of 8`; `ctrl+r` (`session.retry`) ends the wait immediately.
- **Output-limit continuation**: If a call ends with `finish: length` and no tool calls, the kernel injects up to 3 synthetic continuation messages before ending the turn with reason `length`. Truncated tool-call arguments never execute and return an output-limit error.
- **Durable turn boundaries**: Even early startup failures (for example an unreadable session log) record `turn.started` followed by `turn.finished` (`failed`) and mark the prompt receipt `rejected` (`turnFailed`), settling all waiting tasks and parent `agent` calls. Restarts skip `rejected` and `consumed` prompts. If the store fails to commit turn completion, the kernel retries 6 times with exponential backoff starting at 50 ms before failing waiters cleanly so recovery relies strictly on the persisted log.
- **Steering vs. queuing**: Prompts submitted during a running turn steer by default (`delivery: "steer"`), injecting as a user message at the next step boundary (or continuing a turn that was about to stop). Prompts with `delivery: "queue"` wait for the active turn to finish in FIFO order.
- **Read-before-edit guard**: Completed `read`, `write`, and `edit` calls log the resolved path and mtime on the tool part. Any `edit`, or `write` overwriting an existing file, fails if the session never read that path (`<path> has not been read in this session; read it first, then retry`). Creating new files requires no prior read. The read set reconstructs from events across restarts.
- **Atomic writes**: `write` and `edit` write to a temporary file in the target directory, preserve permissions (plus ownership and extended attributes on macOS), and atomically rename over the target (following symlinks so targets replace in place while keeping the symlink). Renaming allocates a new inode, which breaks additional hard links; use a shell command when hard-link identity must be preserved.
- **Session metadata and goals**: `session.update` replaces the session's JSON metadata object wholesale (`session.get` reads it back). `/goal` stores its state under `metadata.goal`; `crates/plasma-kernel/src/goal.rs` starts work on activation and decides after each turn whether to continue, complete, or pause. `session.synthetic` admits kernel-generated messages rendered in the transcript by their `description`.
- **External modification reminders**: Before each step, any tracked file whose disk mtime changed since its last recorded read/write injects a single synthetic user reminder (`<path> changed on disk since you last read or wrote it; read it again before editing it.`) and updates its recorded mtime. Reminders appear as `→ plasma injected` strips and live on the user side so the cached prompt prefix stays stable.

## MCP (Rust)

`plasma-mcp` opens configured MCP connections in the background at kernel startup. The first turn waits up to 10 s for slow connections; subsequent turns wait at most 2 s. Failures emit a one-time `mcp.failed` event (also surfaced by `plasma doctor`) and omit that server's tools. Tool lists refresh at each turn into the cached prefix so `tools/list_changed` takes effect on the next turn.

- **Naming & schemas**: Tools register as `mcp__<server>__<tool>`, sanitized to `[A-Za-z0-9_-]` and capped at 64 chars with a hash suffix on truncation. Name collisions fail that server. Descriptions truncate at 400 chars and `$schema` is stripped.
- **Results**: Text blocks return directly; images, audio, and embedded binary resources collapse into one-line type/size placeholders; `structuredContent` falls back to compact JSON if no text exists. `isError` turns into a tool error, and outputs clip at 25,000 characters with a notice.
- **Cancellation & lifecycles**: Timeouts and interrupts send `notifications/cancelled` (or close the HTTP response stream on MCP `2026-07-28`). Stdio servers run in isolated process groups and exit when the kernel closes; crashing fails both the active call and the server entry.
- **Config management**: `plasma_kernel::mcpcfg` resolves and performs edit-preserving TOML writes for `[mcp.<name>]` layers; `mcpimport` imports definitions from Codex and OpenCode. Live updates via `mcp.server.get|set|remove` and `mcp.import.list|run` reconcile via `Servers::apply`, starting, restarting, or stopping only changed servers. Secrets entered interactively save under `<data>/credentials` (`0600`) and reference `${file:PATH}` in TOML.
- **Inspection & manual toggling**: `mcp.list` returns each server's state, transport, tool count, prompt token cost, and first 20 tools, plus reasons for disabled servers. `experimental.mcp.connect` and `experimental.mcp.disconnect` toggle single servers on demand.
- **Protocol negotiation**: Connections probe `server/discover` with `2026-07-28` `_meta` headers first. A valid response or `2026-07-28` protocol error locks the modern protocol; silence or other responses fall back to `initialize` (`2025-11-25` down to `2025-03-26`) on the same transport. Connection failures and HTTP 401/403/407/429 abort cleanly. `plasma doctor` prints each server's negotiated revision.
- **2026-07-28 HTTP details**: Every POST sends `MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name` (for `tools/call`), and `Mcp-Param-<name>` headers for `x-mcp-header` parameters (tools with invalid annotations are skipped). There is no session cookie, GET stream, or DELETE call. `HeaderMismatch` triggers a re-list and single retry. Servers advertising `tools.listChanged` stream updates over `subscriptions/listen` with backoff and automatic re-list on reconnect.
- **Unsupported client capabilities**: Results without `resultType` count as `complete`. On MCP `2026-07-28`, [`input_required`](https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/mrtr) ends the current call. Continuing requires a new `tools/call`. Plasma advertises no form or URL elicitation, sampling, or roots capability. Servers that need an undeclared capability should return `MissingRequiredClientCapability` (`-32021`) rather than ask for input. Plasma reports either response without showing the prompt, URL, or opaque state. A state-only continuation also stops without retrying. Native questions store answers in the session; they are not consent to send answers to an MCP server. Check the original call’s effects before switching to a client that supports the request. The negotiated 2025 revisions do not define this result. Resources, prompts, tasks, and automatic crash reconnection are also unimplemented (reconnect manually in `/mcp`).
- **OAuth**: HTTP `401` marks a server `needs auth`. `plasma mcp login <name>` (or `l` in `/mcp`) runs OAuth PKCE with RFC 9728 / RFC 8414 discovery, dynamic client registration, and a loopback callback. Tokens save to `<data>/credentials/mcp-oauth-<name>.toml` (`0600`) with single-flight refresh and rotation persistence; rejected refresh tokens reset the server to `needs auth`.
- **Dynamic tool announcements**: Whenever available MCP tools change between turns, the kernel prepends a single synthetic notice (`MCP tools changed. files: +mcp__files__write; git disconnected: -mcp__git__log.`) so the model sees the delta without mutating prior history.

## Memory

Plasma has no built-in memory system. Memory (such as BFM or any other memory server) is an external, provider-agnostic service connected as an ordinary MCP server under `[mcp.<name>]` (see [settings](settings.md#memory-via-mcp)). Do not add recall injection, capture, `/memory` commands, or memory-vendor-specific code to Plasma.

## Skills (Rust)

`plasma_kernel::skill` discovers, indexes, and expands `SKILL.md` directories across personal, command, plugin, and project roots (see [settings](settings.md#skills)). Precedence runs built-ins first, then personal skills, personal commands, plugins, and project layers; earlier owners win name conflicts, while aliases and bare plugin names bind only if unclaimed.

Scans inspect regular files up to 1 MiB, deduplicate symlinked directories, sort entries deterministically, and stop cleanly at fixed entry/file/byte ceilings so large repositories cannot starve your personal skills. `Kernel::skills` caches each directory's index with file/directory mtime fingerprints and rebuilds lazily on change. Plugin `agents/*.md` entries merge directly into `Kernel::agent_defs`.

- **Execution**: `session.command` resolves user-invocable skills case-insensitively at admission and queues them as `prompt.queued` with canonical `{name, args}` (commands never steer a running turn). If Plasma exits mid-expansion, recovery records `skill.failed` (`restart`) and rejects the input instead of re-running partially executed inline shell snippets.
- **Inline shell snippets**: At turn start, the raw `/name args` text becomes the user message. Inline commands discovered in the raw skill template run non-interactively as `shell` tool calls and substitute their stdout.
- **Model-invocable `skill` tool**: When `[skills] model = true` and at least one model-loadable skill exists, the `skill` tool joins the cached prefix, allocating up to 1% of the context window for listings. When empty or disabled, the tool is omitted completely so the prompt prefix stays unchanged.

## Process and session lifetime

Configuration loads at startup. The foreground `plasma` process owns the kernel, active turns, subagents, and background shell process groups. Quitting stops all live session work while leaving append-only JSONL history intact for later resumption via `-c` or `-s <id>`.

## Platforms

See [platforms](platforms.md) for OS-specific behavior and Docker-based Linux testing from macOS, and [Termux](termux.md) for Android.

## System stats (Rust TUI)

The status bar reserves low-priority space for host CPU%, host RAM%, and available workspace disk space (`crates/plasma-tui/src/system_stats.rs`). Sampling runs every 5 seconds off the render thread while the terminal is focused (and refreshes immediately when changing workspace directories):

- **Workspace disk**: Calls `rustix::fs::statvfs` directly on Unix with zero subprocesses and formats binary units (`1.4T free`, `142G free`, `512M free`).
- **Linux and Android/Termux**: Reads `/proc/stat` (stateful tick deltas after a single 120 ms priming read) and `/proc/meminfo` (`MemAvailable`) in-process with zero subprocesses.
- **macOS**: Caches `hw.memsize` and `hw.logicalcpu` once per process, then reads `vm_stat` (Activity-Monitor-style active, wired, and compressed memory) and `ps -A -o %cpu=`.

Each CPU and RAM segment shows a label and percentage. Colors escalate from `SystemStats` to `FeedbackWarning` (CPU >= 70%, RAM >= 75%, disk < min(15 GiB, 10% total)) and `FeedbackError` (CPU/RAM >= 90%, disk < min(5 GiB, 5% total)). Unavailable metrics omit cleanly. Narrow viewports drop disk, RAM, then CPU before any core session fields. Telemetry stays strictly in UI memory and never enters transcripts, logs, or model requests.

Note on provider scope: Plasma runs its own native agent loop against configured provider APIs and does not wrap or shell out to external agent CLIs such as Claude Code.

## Context window (Rust)

`crates/plasma-kernel/src/compact.rs` and `history.rs` keep long-running sessions inside model limits while preserving prompt cache hits:

- **Automatic and manual compaction**: When a step's total input tokens leave less headroom than `[compaction] buffer` (token count or percentage, defaulting to 33,000 tokens: 20,000 output reserve + 13,000 margin) or exceed `[compaction] at`, Plasma runs a single summary step reusing the active system prompt and tools so prompt caching still hits. The summary captures goal, decisions, files touched, current state, open tasks, and next step inside a durable `session.compacted` event; later requests start from that summary plus subsequent messages. Compaction usage records as a `step.started`/`step.finished` pair tagged `compaction` so session totals include it. `/compact` triggers the same flow on demand. Context window size comes from provider config, the built-in table, or defaults to 200k.
- **Tool-output clearing**: The latest 12 tool results stay intact. Claude models on the Anthropic wire use server-side `context_management` (`clear_tool_uses_20250919` triggering at 20 uses and keeping 12, plus `clear_thinking_20251015` preserving thinking blocks) so client-side edits never invalidate signed thinking blocks on Claude 5.1+. Other models replace older results client-side in batches of 8 with `[output cleared: <tool> <subject>; re-run if needed]` to keep cache invalidations infrequent. `agent` and `question` outputs are never cleared.
- **Unchanged file deduplication**: Full `read` calls matching the most recent full read of an unmodified path within the newest 12 results return `File unchanged since your read at step N; refer to that output.` Ranged reads and modified files always read normally.

## Subagents and tasks (Rust)

Top-level sessions expose an `agent` tool supporting `action` = `spawn` (default), `models`, `set_model`, and `compact`. Spawning creates a child session (`parent_id` set) with `description`, `prompt`, optional `run_in_background`, optional `agent` (custom agent type), optional `name` (board slug), optional `workspace` (`inherit` or isolated git `worktree`), and optional `model` (`<provider>/<model>[#<effort>]`, unique bare model ID, `fast`/`strong` tier from `[agents]`, or `inherit`). Unknown providers or unsupported efforts return a tool error rather than silently falling back.

`agent models` lists configured models and IDs from saved provider catalogs. A listed model is not proof of account access. `set_model` changes a running child’s next request; it does not replace a request already in flight or restart a failed task.

- **Custom agent types**: Markdown files with frontmatter (`name`, `description`, `tools`, `model`) in `agents/` across `.plasma` layers (plus built-in `harness-optimizer` and plugin agents) can be invoked directly by you via `@name` in a top-level prompt or by the model via `agent(agent: "<name>", ...)`. User `@name` prompts wait for an active turn instead of steering it, run a single foreground `agent` call with tool restrictions and appended prompt text, and hand the result back to the parent session.
- **Foreground grace & background promotion**: Foreground `agent` calls wait up to 2 s; interrupting the parent within that window cancels the child. Longer runs detach automatically into background tasks (`Task <id> ("<title>") is still running in the background; you will be notified when it finishes.`) and continue independently until finished, cancelled (`x` in the tasks panel or `/tasks`), or parent deletion. The returned answer uses the closing assistant text of the child's final turn (joined across output-limit continuations, omitting pre-tool narration).
- **Task state, checklists & restart recovery**: Task transitions write full `task.updated` snapshots onto the parent log (`crates/plasma-kernel/src/task.rs`), and the root session log persists checklist updates (`todo.updated`, hydrated via `SessionInfo.todos` on reopen). Per-session advisory task locks (`Store::claim_tasks_at`) prevent concurrent processes from recovering tasks owned by a live session. Pending child forms mark the task `waiting` and can be answered directly from the parent view. Reopening a session automatically resumes interrupted subagent tasks in the background; interrupted shell tasks settle as `cancelled`, and `task.restart` (`r` in `/tasks`) reruns a finished subagent task in its child session. Display slugs derive from `name`, description, or agent `name` and gain a `resumed` badge on resume.
- **Scalability**: Store read handles are pooled (8 idle, 16 max open) to prevent FD exhaustion during large swarms. Child turn completion wakes waiters via an indexed store registry rather than per-child broadcast receivers; on the ignored `swarm` benchmark across 100, 500, and 1,000 concurrent children, CPU per child stayed flat at 5-6 ms instead of growing linearly (7, 19, and 30 ms).
- **Concurrency cap**: `[agents] max_concurrent` bounds total active child sessions across the process (unlimited by default). Overflow tasks wait FIFO in `pending` state without failing, and because child sessions cannot spawn children, a full cap never deadlocks.

### Persistent monitors on macOS

The `monitor` agent tool registers a per-user launch agent scoped to the calling session. macOS invokes a private worker in the same Plasma binary for each check; that worker never calls a model. A changed, nonempty result leaves a pending observation under `<data>/monitors/<session>/<name>/`. The attached session delivers it as a synthetic prompt. Closing Plasma stops background shells but leaves monitors running; pending observations can wait until the owner returns.

### Task notifications and background shells

When a background subagent or background shell finishes (`completed`, `failed`, or `cancelled`), the kernel admits a synthetic user message to the parent session so the model never polls:

- Each task formats as `<task-notification>task {id} "{title}" {status}\n{result or error}</task-notification>` with results clipped at 4,000 characters (`(truncated, N more characters)`). Shell task bodies include `exit N`, the trailing 40 lines, and `full log: <path>`.
- Notifications arriving within 150 ms (or while an earlier note is still queued) coalesce into one steering message, bounded to at most one wakeup per 2 s and 32,000 bytes per message. Cancellation-only batches record a transcript line without waking an idle parent.
- Delivery durability tracks `metadata.tasks` on queued prompts and `task.notified` events (when `shell(wait)` consumes completions directly) so restarts deliver missed completions without duplicates.
- **Background shell**: `shell` accepts `run_in_background`, spawns an isolated process group with no default timeout (explicit `timeout` still applies), logs up to 5 MB to `<data>/tasks/<task id>.log`, and registers as a `shell` task. Cancelling the task, deleting the session, or quitting Plasma kills the process group.
- **Foreground shell grace**: Model shell calls without `run_in_background` wait up to 30 s (`Config::shell_grace`) before detaching into a background task (clearing the implicit 2-minute foreground timeout while preserving any explicit `timeout`); operator `!` commands keep a 2 s grace so the prompt frees quickly.
- **Resource governor**: Optional per-environment in-process command scheduler (`crates/plasma-kernel/src/resources.rs`, off by default, configurable in `/settings` and `[resources]` in `~/.plasma/config.toml`). Each execution environment (host, `plasma sandbox`, and `isolation: "docker"` workers) owns an independent `Governor` inherited by all its subagents. Commands queue FIFO by priority (foreground ahead of background/subagent work) against environment reservations, measured process-tree RSS/CPU, and live physical machine headroom without requiring a central daemon. On Linux, commands attach to delegated cgroup v2 leaves when available and fall back to `/proc` tree monitoring; on macOS, batched `ps` process-group monitoring enforces memory and process budgets on breach; Docker sandboxes also apply `--memory`, `--cpus`, and `--pids-limit` at container creation. Live active/queued counts and memory usage stream over `"resources.updated"` to the TUI status bar.
- **Blocking wait & sleep guard**: `shell` with `wait: <seconds>` (1-600, no `command`) blocks inside the turn, returning immediately on any undelivered completion or returning the last 40 log lines of running tasks when the timer expires. A foreground `sleep N` command (>= 30 s while a background task is active, or >= 5 s when reading `tasks/task_...`) fails immediately and directs the model to use `wait`.
