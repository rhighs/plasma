# Architecture

`plasma` ships as one standalone binary. Whether you open the interactive TUI or run a one-shot command (`plasma run` / `plasma ask`), everything executes in-process against the kernel and persists each session to an append-only JSONL file under `store/sessions/`. There is no background daemon or SQLite database, and multiple terminals can run side by side. The only listener is the opt-in foreground `plasma serve` model gateway (see [Gateway](serve.md)); it forwards provider calls and runs no kernel, tools or sessions.

```mermaid
flowchart LR
    CLI[plasma] --> TUI[Terminal UI]
    CLI --> Run[run / ask]
    CLI --> ACP[ACP v2 stdio]
    CLI --> Serve[serve gateway]
    TUI --> Kernel
    Run --> Kernel
    ACP --> Kernel
    Kernel --> Store[(store/*.jsonl)]
    Kernel --> Tools[Providers and tools]
    Serve --> Providers[Providers]
```

| Crate | Responsibility |
| --- | --- |
| `plasma-store` | Per-session append-only JSONL event logs (`store/sessions/<id>.jsonl`), lazy in-memory projections, compact catalog (`store/index.json`) plus an append-only catalog journal (`store/index.log`) that each append extends with only the touched sessions and that is folded back into `index.json` on open, rebuild, or past 1 MiB, and short per-write/per-session file locks. A write marks `store/.write.lock` until its catalog entry is saved, and an append scans the sessions folder only after an unfinished write or a replaced `index.json`; opening the store always scans. If saving the catalog fails, the events are kept and the store warns. A damaged `index.json` or `index.log` is rebuilt from the session files. A session file with a damaged line is skipped with a warning that names it, and is never changed. Stores without `index.log` open unchanged; older binaries ignore the journal and recover newer sessions from session file sizes on open. |
| `plasma-provider` | Wire adapters for Anthropic Messages, Google Gemini (`generateContent`), OpenAI Chat Completions, and OpenAI Responses, built-in presets, `[providers.<name>]` loading, API keys, and ChatGPT / Anthropic OAuth. |
| `plasma-mcp` | Native MCP client for stdio and streamable HTTP servers (MCP `2026-07-28`, falling back to `initialize` revisions `2025-11-25` through `2025-03-26`), exposing tools as `mcp__<server>__<tool>`. |
| `plasma-tools` | Built-in `read`, `write`, `edit`, `glob`, `grep`, `shell` (with optional `cwd`), `question`, `web_fetch`, and `web_search` (keyless Exa unless `[web.search]` sets another provider or `none`). |
| `plasma-kernel` | Sessions, prompt admission, step execution, crash/restart recovery, system prompt assembly, skills, compaction, subagents, and background task orchestration. |
| `plasma-acp` | Foreground Agent Client Protocol (ACP v2) stdio server bridging ACP v2 session lifecycle and updates onto `plasma-kernel`. See [ACP](acp.md). |
| `plasma-gateway` | Foreground local HTTP gateway behind `plasma serve`: decodes OpenAI chat completions, Anthropic messages, or OpenAI responses requests into provider requests and streams replies back in the same dialect. See [Gateway](serve.md). |
| `plasma-cli` | The `plasma` entrypoint: config loading, interactive launch, `run`/`ask`/`acp`/`serve`, `doctor`, `mcp`, `login`, `update`, and utility subcommands. |
| `plasma-protocol` | Shared request, response, and event types across the in-process kernel boundary. |
| `plasma-tui-core` | Pure `AppState` reducer (`Msg`, `Effect`) with zero I/O. |
| `plasma-tui` | Terminal lifecycle, keyboard input, layout, rendering, background shell viewer, host telemetry sampling, and diagnostic logging. |

`plasma-tui-core` stays purely functional. `plasma-tui` drives it through direct in-process calls and event channels.

## Store compatibility

Old sessions without `model_scoped` keep using the saved global model selection, then the configured model. If neither exists, Plasma leaves the sessions unpinned and starts without requiring a model.

Config layers stack from `~/.plasma` down through every `.plasma/` directory to your current working directory. User-level `[providers.<name>]` and `[tui]` live in `~/.plasma/config.toml` (the TUI never edits `[tui]`, while `/settings` `compact at` / `[skills]` / `[resources]`, `/connect custom`, and `/mcp` update their own tables in `~/.plasma/config.toml`), and runtime data lives under `~/.local/share/plasma`. See [settings](settings.md).

## Providers (Rust)

`crates/plasma-provider` implements inference with no dependency on the kernel or session store.

- **Uniform streaming model**: One request struct (`ModelRequest`: system prompt, messages containing text, reasoning, tool calls, and tool results, JSON Schema tool definitions, output cap, reasoning effort) feeds a stream of typed `Delta` events (text, reasoning, signature, tool start/args/end, single `Usage`, single `Finish`). Streams terminate after `Finish` or their first typed `Error`, and tool `idx` reflects call order consistently across wires.
- **Four wires**: Anthropic Messages (`anthropic`), Google Gemini (`gemini` via `/models/<model>:streamGenerateContent?alt=sse` and `x-goog-api-key`), OpenAI Chat Completions (`openai-chat`), and OpenAI Responses (`openai-responses`). An `idle` timeout guards both response headers and gaps between chunks.
- **Reasoning & prompt caching**: `history::request` replays stored reasoning blocks only to the exact model that generated them, preventing encrypted or signed blocks from leaking across models. OpenAI Responses sends `store: false`, requests `reasoning.encrypted_content`, and replays each step's encrypted reasoning across tool calls within the turn. Gemini replays `thought` blocks and `thoughtSignature` metadata on reasoning, text, and `functionCall` parts (injecting Google's `skip_thought_signature_validator` fallback when switching onto Gemini 3/4 with unsigned tool history), normalizes tool schemas for `parametersJsonSchema`, and maps effort levels to `thinkingLevel` (Gemini 3/4) or `thinkingBudget` (Gemini 2.5). OpenAI Responses and first-party OpenAI Chat attach a per-session `prompt_cache_key`; Anthropic marks up to 4 ephemeral cache breakpoints across tools, system prompt, and the last two user messages.
- **Chat Completions continuity**: Stored tool calls preserve `extra_content` verbatim for the originating model. When no user message follows the latest assistant step, Chat Completions replays `reasoning_content` (and every assistant step of the current turn for DeepSeek with tools) so reasoning models continue their plan across tool calls without re-planning every step; older turns omit it.
- **Built-in presets, custom gateways, and credentials**: Compiled-in presets stay dormant until configured or connected, and custom gateways, preset overrides, and env-var / `<cred_dir>` credential and OAuth token paths are documented in [Providers](settings.md#providers).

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
- **Cancellation & lifecycles**: Timeouts and interrupts send `notifications/cancelled` (or close the HTTP response stream on MCP `2026-07-28`). Stdio servers run in isolated process groups and exit when the kernel closes. A crash or HTTP transport error fails the active call without replaying it, marks the server failed, and reconnects it after a backoff (1 s doubling to 60 s, reset after 30 s up); if that reconnect fails, the server stays failed. An expired HTTP session (404 with a session id) re-initializes and retries the call once. A dropped legacy HTTP+SSE GET stream reconnects with the same backoff and re-lists tools; 401/404/405 on the GET stops it.
- **Config management**: `plasma_kernel::mcpcfg` resolves and performs edit-preserving TOML writes for `[mcp.<name>]` layers. Live updates via `mcp.server.get|set|remove` reconcile via `Servers::apply`, starting, restarting, or stopping only changed servers. Secrets entered interactively save under `<data>/credentials` (`0600`) and reference `${file:PATH}` in TOML.
- **Inspection & manual toggling**: `mcp.list` returns each server's state, transport, tool count, prompt token cost, and first 20 tools, plus reasons for disabled servers. `experimental.mcp.connect` and `experimental.mcp.disconnect` toggle single servers on demand.
- **Protocol negotiation**: Connections probe `server/discover` with `2026-07-28` `_meta` headers first. A valid response or `2026-07-28` protocol error locks the modern protocol; silence or other responses fall back to `initialize` (`2025-11-25` down to `2025-03-26`) on the same transport. Connection failures and HTTP 401/403/407/429 abort cleanly. `plasma doctor` prints each server's negotiated revision.
- **2026-07-28 HTTP details**: Every POST sends `MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name` (for `tools/call`), and `Mcp-Param-<name>` headers for `x-mcp-header` parameters (tools with invalid annotations are skipped). There is no session cookie, GET stream, or DELETE call. `HeaderMismatch` triggers a re-list and single retry. Servers advertising `tools.listChanged` stream updates over `subscriptions/listen` with backoff and automatic re-list on reconnect.
- **Unsupported client capabilities**: Results without `resultType` count as `complete`. On MCP `2026-07-28`, [`input_required`](https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/mrtr) ends the current call. Continuing requires a new `tools/call`. Plasma advertises no form or URL elicitation, sampling, or roots capability. Servers that need an undeclared capability should return `MissingRequiredClientCapability` (`-32021`) rather than ask for input. Plasma reports either response without showing the prompt, URL, or opaque state. A state-only continuation also stops without retrying. Native questions store answers in the session; they are not consent to send answers to an MCP server. Check the original call’s effects before switching to a client that supports the request. The negotiated 2025 revisions do not define this result. Resources, prompts, and tasks are also unimplemented.
- **OAuth**: HTTP `401` marks a server `needs auth`. `plasma mcp login <name>` (or `l` in `/mcp`) runs OAuth PKCE with RFC 9728 / RFC 8414 discovery, dynamic client registration, and a loopback callback. Tokens save to `<data>/credentials/mcp-oauth-<name>.toml` (`0600`) with single-flight refresh and rotation persistence; rejected refresh tokens reset the server to `needs auth`.
- **Dynamic tool announcements**: Whenever available MCP tools change between turns, the kernel prepends a single synthetic notice (`MCP tools changed. files: +mcp__files__write; git disconnected: -mcp__git__log.`) so the model sees the delta without mutating prior history.

## Memory

Plasma has no built-in memory system. Memory (such as Superaligned or any other memory server) is an external, provider-agnostic service connected as an ordinary MCP server under `[mcp.<name>]` (see [settings](settings.md#memory-via-mcp)). Do not add recall injection, capture, `/memory` commands, or memory-vendor-specific code to Plasma.

## Skills (Rust)

`plasma_kernel::skill` discovers, indexes, and expands `SKILL.md` directories across personal, command, plugin, and project roots (see [settings](settings.md#skills)). Precedence runs built-ins first, then personal skills, personal commands, plugins, and project layers; earlier owners win name conflicts, while aliases and bare plugin names bind only if unclaimed.

Scans inspect regular files up to 1 MiB, deduplicate symlinked directories, sort entries deterministically, and stop cleanly at fixed entry/file/byte ceilings so large repositories cannot starve your personal skills. `Kernel::skills` caches each directory's index with file/directory mtime fingerprints and rebuilds lazily on change. Plugin `agents/*.md` entries merge directly into `Kernel::agent_defs`.

- **Execution**: `session.command` resolves user-invocable skills case-insensitively at admission and queues them as `prompt.queued` with canonical `{name, args}` (commands never steer a running turn). If Plasma exits mid-expansion, recovery records `skill.failed` (`restart`) and rejects the input instead of re-running partially executed inline shell snippets.
- **Inline shell snippets**: At turn start, the raw `/name args` text becomes the user message. Inline commands discovered in the raw skill template run non-interactively as `shell` tool calls and substitute their stdout.
- **Model-invocable `skill` tool**: When `[skills] model = true` and at least one model-loadable skill exists, the `skill` tool joins the cached prefix, allocating up to 1% of the context window for listings. When empty or disabled, the tool is omitted completely so the prompt prefix stays unchanged.

## Process and session lifetime

Configuration loads at startup. The foreground `plasma` process owns the kernel, active turns, subagents, and background shell process groups. Quitting stops all live session work while leaving append-only JSONL history intact for later resumption via `-c` or `-s <id>`.

## Platforms

See [platforms](platforms.md) for OS-specific behavior, and [Termux](termux.md) for Android.

## System stats (Rust TUI)

The status bar reserves low-priority space for host CPU%, host RAM%, and available workspace disk space. The TUI asks for them every 5 seconds off the render thread while the terminal is focused (and immediately when changing workspace directories). `crates/plasma-tui/src/system_stats.rs` reads only the disk space; CPU and RAM come from the in-process `resource_status` call. `crates/plasma-kernel/src/host_metrics.rs` is the only CPU and RAM sampler; the resource limits use the same sample for up to 1.5 seconds:

- **Workspace disk**: Calls `rustix::fs::statvfs` directly on Unix with zero subprocesses and formats binary units (`1.4T free`, `142G free`, `512M free`).
- **Linux and Android/Termux**: Reads `/proc/stat` (tick deltas between samples, with a second read after 120 ms when there is no earlier one) and `/proc/meminfo` (`MemAvailable`) in-process with zero subprocesses.
- **macOS**: Reads `hw.memsize` once per process, then `vm_stat` using the macOS Activity Monitor memory formula `(anonymous - purgeable) + wired + compressed` (falling back to total minus free, inactive, and speculative pages when those counters are absent) and `ps -A -o %cpu=` for CPU%. `sysctl -n vm.loadavg` gives the load average for the `<plasma-state>` tag below.

Each CPU and RAM segment shows a label and percentage. Colors escalate from `SystemStats` to `FeedbackWarning` (CPU >= 70%, RAM >= 75%, disk < min(15 GiB, 10% total)) and `FeedbackError` (CPU/RAM >= 90%, disk < min(5 GiB, 5% total)). Unavailable metrics omit cleanly. Narrow viewports drop disk, RAM, then CPU before any core session fields. These figures stay in memory and never enter transcripts or logs. Separately, `crates/plasma-kernel/src/runtime_stats.rs` attaches an ephemeral `<plasma-state ... host="load:... ram:...% disk:...G"/>` tag to host model requests (omitted in sandboxes, where `sandbox="/workspace"` is sent instead, and detached immediately so it is never persisted to transcripts).

Note on provider scope: Plasma runs its own native agent loop against configured provider APIs and does not wrap or shell out to external agent CLIs such as Claude Code.

## Context window (Rust)

`crates/plasma-kernel/src/compact.rs` and `history.rs` keep long-running sessions inside model limits while preserving prompt cache hits:

- **Automatic and manual compaction**: When a step's total input tokens leave less headroom than `[compaction] buffer` (token count or percentage, defaulting to 33,000 tokens: 20,000 output reserve + 13,000 margin) or exceed `[compaction] at`, Plasma runs a single summary step reusing the active system prompt and tools so prompt caching still hits. The summary captures goal, decisions, files touched, current state, open tasks, and next step inside a durable `session.compacted` event; later requests start from that summary plus subsequent messages. Compaction usage records as a `step.started`/`step.finished` pair tagged `compaction` so session totals include it. `/compact` triggers the same flow on demand. Context window size comes from provider config, the built-in table, or defaults to 200k.
- **Tool-output clearing**: The latest 12 tool results stay intact. Claude models on the Anthropic wire use server-side `context_management` (`clear_tool_uses_20250919` triggering at 20 uses and keeping 12, plus `clear_thinking_20251015` preserving thinking blocks) so client-side edits never invalidate signed thinking blocks on Claude 5.1+. Other models replace older results client-side in batches of 8 with `[output cleared: <tool> <subject>; re-run if needed]` to keep cache invalidations infrequent. `agent` and `question` outputs are never cleared.
- **Unchanged file deduplication**: Full `read` calls matching the most recent full read of an unmodified path within the newest 12 results return `File unchanged since your read at step N; refer to that output.` Ranged reads and modified files always read normally.

## Subagents and tasks (Rust)

Top-level sessions expose an `agent` tool supporting `action` = `spawn` (default), `models`, `set_model`, and `compact`. Spawning creates a child session (`parent_id` set) with `description`, `prompt`, optional `run_in_background`, optional `agent` (custom agent type), optional `name` (board slug), optional `workspace` (`inherit` or isolated git `worktree`), optional `isolation` (`inherit` or `docker` for an empty, disposable container workspace), and optional `model` (`<provider>/<model>[#<effort>]`, unique bare model ID, `fast`/`strong` tier from `[agents]`, or `inherit`). Unknown providers or unsupported efforts return a tool error rather than silently falling back.

`agent models` lists configured models and IDs from saved provider catalogs. A listed model is not proof of account access. `set_model` changes a running child’s next request; it does not replace a request already in flight or restart a failed task.

- **Custom agent types**: Markdown files with frontmatter (`name`, `description`, `tools`, `model`) in `agents/` across `.plasma` layers (plus plugin agents) can be invoked directly by you via `@name` in a top-level prompt or by the model via `agent(agent: "<name>", ...)`. User `@name` prompts wait for an active turn instead of steering it, run a single foreground `agent` call with tool restrictions and appended prompt text, and hand the result back to the parent session.
- **Foreground grace & background promotion**: Foreground `agent` calls wait up to 2 s; interrupting the parent within that window cancels the child. Longer runs detach automatically into background tasks (`Task <id> ("<title>") is still running in the background; you will be notified when it finishes.`) and continue independently until finished, cancelled (`x` in the tasks panel or `/tasks`), or parent deletion. The returned answer uses the closing assistant text of the child's final turn (joined across output-limit continuations, omitting pre-tool narration).
- **Task state, checklists & restart recovery**: Task transitions write full `task.updated` snapshots onto the parent log (`crates/plasma-kernel/src/task.rs`), and the root session log persists checklist updates (`todo.updated`, hydrated via `SessionInfo.todos` on reopen). Per-session advisory task locks (`Store::claim_tasks_at`) prevent concurrent processes from recovering tasks owned by a live session. Pending child forms mark the task `waiting` and can be answered directly from the parent view. Reopening a session automatically resumes interrupted subagent tasks in the background; interrupted shell tasks settle as `cancelled`, and `task.restart` (`r` in `/tasks`) reruns a finished subagent task in its child session. Display slugs derive from `name`, description, or agent `name`.
- **Scalability**: `Store::reader` shares the writer's in-memory state instead of opening per-read file handles, and refreshes it when another process changes the on-disk index, journal, or meta log, so sessions written by a concurrent `plasma run` appear without a restart. Child turn completion wakes waiters via an indexed store registry rather than per-child broadcast receivers; on the ignored `swarm` benchmark across 100, 500, and 1,000 concurrent children, CPU per child stayed flat at 5-6 ms instead of growing linearly (7, 19, and 30 ms).
- **Concurrency cap**: `[agents] max_concurrent` bounds total active child sessions across the process (unlimited by default). Overflow tasks wait FIFO in `pending` state without failing, and because child sessions cannot spawn children, a full cap never deadlocks.

### Task notifications and background shells

When a background subagent or background shell finishes (`completed`, `failed`, or `cancelled`), the kernel admits a synthetic user message to the parent session so the model never polls:

- Each task formats as `<task-notification>task {id} "{title}" {status}\n{result or error}</task-notification>` with results clipped at 4,000 characters (`(truncated, N more characters)`). Shell task bodies include `exit N`, the trailing 40 lines, and `full log: <path>`.
- Notifications arriving within 150 ms (or while an earlier note is still queued) coalesce into one steering message, bounded to at most one wakeup per 2 s and 32,000 bytes per message. Cancellation-only batches record a transcript line without waking an idle parent.
- Delivery durability tracks `metadata.tasks` on queued prompts and `task.notified` events (when `shell(wait)` consumes completions directly) so restarts deliver missed completions without duplicates.
- **Background shell**: `shell` accepts `run_in_background`, spawns an isolated process group with no default timeout (explicit `timeout` still applies), logs up to 5 MB to `<data>/tasks/<task id>.log`, and registers as a `shell` task. Cancelling the task, deleting the session, or quitting Plasma kills the process group.
- **Foreground shell grace**: Model shell calls without `run_in_background` wait up to 30 s (`Config::shell_grace`) before detaching into a background task (clearing the implicit 2-minute foreground timeout while preserving any explicit `timeout`); operator `!` commands keep a 2 s grace so the prompt frees quickly.
- **Resource governor**: Optional per-environment in-process command scheduler (`crates/plasma-kernel/src/resources.rs`, off by default, configurable in `/settings` and `[resources]` in `~/.plasma/config.toml`). Each execution environment (host, `plasma sandbox`, and `isolation: "docker"` workers) owns an independent `Governor` inherited by all its subagents. Commands queue FIFO by priority (foreground ahead of background/subagent work) against environment reservations, measured process-tree RSS/CPU, and live physical machine headroom without requiring a central daemon. On Linux, commands attach to delegated cgroup v2 leaves when available and fall back to `/proc` tree monitoring; on macOS, batched `ps` process-group monitoring enforces memory and process budgets on breach; Docker sandboxes also apply `--memory`, `--cpus`, and `--pids-limit` at container creation. Live active/queued counts and memory usage stream over `"resources.updated"` to the TUI status bar.
- **Blocking wait & sleep guard**: `shell` with `wait: <seconds>` (1-600, no `command`) blocks inside the turn, returning immediately on any undelivered completion or returning the last 40 log lines of running tasks when the timer expires. A foreground `sleep N` command (>= 30 s while a background task is active, or >= 5 s when reading `tasks/task_...`) fails immediately and directs the model to use `wait`.
