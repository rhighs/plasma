# Architecture

Plasma is one Rust workspace. `plasma` attaches to, or starts, a persistent detached background server (`plasma serve`: the kernel and the HTTP/SSE server) and spawns the terminal client, `plasma-tui`, with a one-line JSON handshake on stdin.

```
plasma-tui ──HTTP + SSE──▶ plasma-server ──▶ plasma-kernel ──▶ plasma-provider (cells)
  plasma-tui-core (reducer)                    │  hooks (ACLP)   plasma-tools
  plasma-protocol (client)                     │  agents, tasks  plasma-workflow (QuickJS)
                                               ▼
                                         plasma-store (SQLite event log)
```

| Crate | Owns |
|---|---|
| `plasma-store` | SQLite schema and migrations, the append-only event log (global `stream_seq`, per-session `seq`), projections, snapshot watermarks, the data-dir lock. |
| `plasma-provider` | Provider cells: OpenAI Chat, OpenAI Responses and Anthropic wires, built-in presets, installable `cell.toml`, API keys and the ChatGPT subscription login. |
| `plasma-mcp` | The native MCP client: `[mcp.<name>]` servers over stdio and streamable HTTP (MCP 2026-07-28, falling back to the `initialize` revisions 2025-11-25 to 2025-03-26), their tools as `mcp__<server>__<tool>`, `call` and per-server status. MCP stays native and is not a cell. |
| `plasma-tools` | read, write, edit, glob, grep, shell (optionally in a `cwd`), question, `web_fetch` and `web_search` (keyless Exa unless `[web.search]` picks another provider or `none`) tools; permission rules (deny > ask > allow); read-only VCS status and diff. |
| `plasma-agent` | The bare agent loop: stream a step, collect it, retry, run tools, repeat. No sessions, storage or prompts; usable as a library on its own. |
| `plasma-kernel` | Sessions, admission, the step loop, restart recovery, hooks on ACLP events, the system prompt, subagents and tasks, the workflow runner. |
| `plasma-workflow` | Workflow scripts on embedded QuickJS with a durable journal. |
| `plasma-server` | The HTTP operations in `plasma_protocol::OPERATIONS` and the SSE stream with cursor resume. |
| `plasma-cli` | The `plasma` binary: config, server discovery, `serve`, `login`, `doctor`, the TUI launch. |
| `plasma-protocol` | The client types and operation table; `openapi.json` beside it is the contract document its contract test checks. |
| `plasma-tui-core` | The pure `AppState` reducer (`Msg`, `Effect`), no I/O. |
| `plasma-tui` | Terminal, keys, rendering, files and logs. |

Dependency direction: `plasma-protocol → plasma-tui-core → plasma-tui`, with no dependency on the server crates. `plasma-store`, `plasma-provider`, `plasma-tools` and `plasma-protocol` depend on no workspace crate; `plasma-agent` on the provider; `plasma-workflow` depends on the store; `plasma-mcp` on no workspace crate; `plasma-kernel` on agent, store, provider, tools, mcp and workflow; `plasma-server` on the kernel and the protocol types; `plasma-cli` on kernel, server, mcp, provider and store. The TUI is a separate process.

Configuration is every `.plasma/` layer from `~/.plasma` down to the working directory, cells under `~/.config/plasma/cells/`, data under `~/.local/share/plasma`. The TUI reads `[tui]` of `~/.plasma/config.toml` for client settings and never writes it. See [settings](settings.md).

## Provider cells (Rust)

`crates/plasma-provider` is the Rust inference layer for the kernel rewrite. It has no kernel or store dependency.

- One request shape (`ModelRequest`: system, messages of text, reasoning, tool-call and tool-result parts, tools as JSON Schema, max tokens, effort, thinking budget) and one stream of `Delta` values (text, reasoning, signature, tool start/args/end, one `Usage`, one `Finish`). A stream ends after `Finish` or its first typed `Error`. Tool `idx` is the call's ordinal in the response on every wire.
- Three wire adapters: Anthropic Messages, OpenAI Chat Completions and OpenAI Responses. The same logical response produces the same deltas on all three. `idle` bounds the wait for the response head and every chunk.
- Reasoning goes back only to the model that wrote it (`history::request` keeps a message's reasoning only when its `model` is the step's): another model cannot read a provider's signed or encrypted thinking. Anthropic gets signed thinking blocks. OpenAI Responses, sent with `store: false`, asks for `reasoning.encrypted_content` and gets each step's encrypted reasoning item of the current turn back, so GPT keeps its chain of thought across tool calls.
- Chat Completions keeps a tool call's `extra_content` (Gemini 3's `thought_signature`) in the stored tool part and sends it back verbatim on the call, only to the model that wrote it; Gemini rejects the next step of a tool loop without it.
- Chat Completions sends the reasoning of the latest assistant step back as `reasoning_content` while no user text follows it, so a model that thinks before each tool call (GLM, Kimi, DeepSeek) continues its plan instead of re-planning every step; older steps go without it so the input does not grow with every step's thinking. A cell with the DeepSeek style sends the reasoning of every earlier assistant step while the request has tools, because DeepSeek's thinking mode answers 400 otherwise. In a replayed 20-step GLM 5.3 flash session this cut the next step's reasoning from a median 2,969 to 586 tokens (3 runs each, wide spread) for about 11k more input tokens.
- A cell is the plugin unit. Built-in provider cells are presets compiled into the binary: `anthropic`, `openai` (Responses), `openai-compatible` (`localhost:8000`), `gemini`, `openrouter`, `groq`, `deepseek`, `mistral`, `xai`, `ollama`, `lmstudio`. An installed cell is `~/.config/plasma/cells/<name>/cell.toml` and replaces the built-in of the same name:

  ```toml
  kind = "provider"
  wire = "openai-chat"            # or "openai-responses", "anthropic"
  base_url = "https://api.together.xyz/v1"
  auth = { env = "TOGETHER_API_KEY" }   # optional; `header = "api-key"` overrides the wire default

  [headers]
  x-team = "core"

  [[models]]
  id = "meta-llama/Llama-3.3-70B-Instruct-Turbo"
  price = { input = 0.88, output = 0.88 }   # USD per million tokens
  ```

- A key comes from the cell's env var, else from `<cred_dir>/<cell name>`; it is never logged. `Auth::ChatGpt` cells use the ChatGPT subscription login (`login_url`, `callback`, `complete_login`); its token lives in `<cred_dir>/chatgpt.toml` (0600) and refreshes on demand. The Anthropic cell uses an API key.

## Step loop (Rust)

A turn runs steps until the model stops; one step is one model call (`crates/plasma-kernel/src/turn.rs`).

- Each request carries the model's output cap and the configured effort (`Provider::tune`), an opaque label clamped to the model's `Levels` (declared in `cell.toml`, else reported by the provider and cached, else the built-in family table): Anthropic gets `max_tokens`, `thinking` (adaptive, or a budget on 4.5 models) and `output_config.effort`; OpenAI Responses gets `max_output_tokens` and `reasoning.effort`; chat cells get `reasoning_effort`, `reasoning.effort` (OpenRouter) or `thinking` (DeepSeek) for models that have levels.
- Consecutive `read`, `glob`, `grep`, `web_fetch`, `web_search`, MCP and foreground `agent` calls of one step run together, at most 10 at a time, and are recorded and returned in call order. Shell commands and edits run alone, in order, so a write or a shell command never overlaps another call. An interrupt cancels every call in flight and starts none of the step's remaining ones; they end `interrupted`.
- A model call that fails with a retryable error (HTTP 408, 409, 429, 500, 502, 503, 504, 520-524 or 529, an overload, rate-limit or server error inside the stream, a transport error, a cut-off stream; a request that cannot be built, such as an invalid header value, is not retried) is retried up to 8 times, whatever it streamed: a step's parts are stored and its tools run only once a call completes, so the request is sent again whole and the client clears what the failed attempt streamed: it waits 2 s, then twice as long each time up to 30 s, or the provider's `Retry-After`; a `Retry-After` over 5 minutes fails the step instead. Each wait records `step.retrying` (`attempt`, `of`, `wait_ms`, `next_at`, `error`), sent as `session.status` with type `retry`; the client shows `retrying in Ns · attempt n of 8` on the status line, and `/retry` (`session.retry`) ends the wait at once.
- A response cut off by the output limit (`finish: length`) without tool calls gets a synthetic user message asking the model to continue, up to 3 times; then the turn ends with reason `length`. A tool call whose arguments were cut off does not run; it fails with an output-limit error.
- Every turn ends durably. A turn that fails before it starts, such as when the kernel cannot read its own session, is recorded as `turn.started` then `turn.finished` with reason `failed` and a sanitised error, and its prompt's receipt becomes `rejected` (`reason.type` `turnFailed`), so a waiting task, the parent's `agent` call and the session status all settle. A restart does not replay a prompt whose receipt is `rejected` or `consumed`. A store that refuses the end of any turn is retried 6 times, waiting 50 ms and doubling, and the turn keeps its own outcome if the store then takes it. If it never does, a waiter on that turn's request stops waiting and fails the task, saying the turn could not be recorded, and a restart recovers from what the log holds.
- A prompt sent while a turn runs steers it by default (`delivery: "steer"`): at the next step boundary it becomes a user message of the running turn, and a turn that would stop continues with it. A `delivery: "queue"` prompt waits for the turn to end, in order.
- Read before edit: a completed `read`, `write` or `edit` records the resolved path and its mtime in the tool part (`file`). An `edit`, or a `write` over an existing file, whose path no such part of the session names fails with `<path> has not been read in this session; read it first, then retry`, before any permission prompt. Creating a file needs no read. The set folds from the event log, so it survives a restart.
- Overwrites are atomic: `write` and `edit` stage the new content in a temporary file in the target's directory, copy the target's mode, owner and extended attributes onto it, then rename it over the target (a symlink is followed, so its target is replaced and the link stays). A reader never sees a half-written file and a failed write leaves the old content. The rename gives the path a new inode, so a hard link to the file is split: the other names keep the old content and the written path stops sharing it. Plasma does not write through the inode to keep links; edit such a file with a shell command if the link matters.
- Session metadata is a JSON object on the session, replaced whole by `session.update` and read back by `session.get`. `/goal` keeps its goal under `metadata.goal`; the kernel (`crates/plasma-kernel/src/goal.rs`) starts work when the goal becomes active and decides after each model turn whether to continue, complete or pause it. `session.synthetic` admits a message the model reads like a prompt and the transcript shows by its `description`.
- Change reminders: before each model call, every recorded file whose mtime differs from its newest record gets one synthetic user part, `<path> changed on disk since you last read or wrote it; read it again before editing it.`, which records the new mtime so it fires once per change. The client shows such kernel-added messages as a `→ plasma injected` strip, not as the user's prompt. Reminders are user-side, never in the system prompt, so the cached prefix does not change.

## Kernel hooks and ACLP (Rust)

`crates/plasma-kernel` emits its lifecycle as ACLP standard events (`aclp::events` params from `superaligned-to/aclp-rs`). Native policies and ACLP endpoints attach through one `Hook` trait keyed by the event method.

- At the four guarded boundaries (`input.submitted`, `model.requested`, `tool.requested`, `permission.requested`), request hooks run in order before the kernel continues. A deny stops the chain and beats any earlier allow. A tool-argument rewrite feeds the next hook and is what runs. Permitted effects: `input.submitted` deny, context or title; `model.requested` deny or context (appended to the system prompt for that call); `tool.requested` deny or rewrite; `permission.requested` allow or deny, answered without asking the operator. Other outcomes are ignored.
- Each non-noop outcome is one durable `hook.decision` event with method, run, actor (a policy name, or an ACLP binding's `name`), `source` (`native` or `aclp`), revision, the tool call or request it concerned, and the outcome. A context outcome carries exactly the text injected: all hooks at one boundary share 16 KiB and 64 items, and a cut outcome adds `truncated`, `offered_bytes` and `omitted_items`; a rewrite carries the arguments before and after. The server projects `aclp` decisions as `synthetic` messages (`metadata.source = "aclp"`) in `session.message.list` and as the live `session.hook.decided` event; failed deliveries are live `session.hook.skipped` events.
- A native hook that errs or misses `hook_deadline` (50 ms) is skipped and reported live as `hook.skipped`. An ACLP request that fails, times out or returns an invalid result denies, as the protocol requires.
- Notification hooks drain a bounded queue each (`hook_queue`); overflow is dropped and counted in `Kernel::hook_drops`.
- ACLP bindings come from `Config::aclp`, which `plasma` fills from the `[[aclp]]` entries of the trusted `.plasma/config.toml` layers: `{ name, events, url, delivery = "request" | "notification", deadline_ms, version, token }`. `Kernel::set_aclp` swaps them for later events (`location.reload`, `aclp.server.set`) and `Kernel::aclp_stats` returns each binding's counters (allows, denies, contexts, rewrites, delivered, failures, timeouts, last latency). A notification counts as delivered only once its endpoint answers `202`; a refusal, transport error or deadline counts as a failure or timeout and emits `hook.skipped`. Delivered means admitted, not that the endpoint's callback succeeded. The client sends `ACLP-Client: plasma/<version>` and only the events the binding names. Request delivery is accepted only for guarded events. Result contract (`result_schema`): `{ decision?: "allow" | "deny", reason?, arguments?, context? }`; `{}` is a no-op.
- Native policy `title` titles an untitled session from its first prompt line, with no model call. Permission rules stay in `plasma-tools`, where subjects are resolved.

## MCP (Rust)

`plasma-mcp` connects every configured server in the background when the kernel opens. The first turn waits up to 10 s for servers still connecting; a server that fails is reported once as a live `mcp.failed` event and `plasma doctor`, and its tools are absent. Tools are listed per turn into the cached prefix, so a `tools/list_changed` notification takes effect on the next turn.

- A tool is `mcp__<server>__<tool>`, sanitised to letters, digits, `_` and `-` and cut to 64 characters with a hash suffix. A collision fails that server. Descriptions are cut to 400 characters and `$schema` is dropped.
- A call asks under the tool name `mcp` with the full tool name as the subject (`plasma-tools::permit`), so `tool = "mcp"`, `pattern = "mcp__github__*"` covers one server. Default is ask. `readOnlyHint` is kept on the tool but never allows a call.
- A result is its text blocks; an image, audio or embedded binary resource becomes a one-line placeholder with its type and size; `structuredContent` is used as compact JSON when there is no text. `isError` is a tool error. A result is cut at 25,000 characters with a note.
- Timeouts and cancels send `notifications/cancelled`; over 2026-07-28 HTTP closing the response stream is the cancel. A stdio server runs in its own process group and dies with the kernel; a crash fails the call in flight and the server.
- `plasma_kernel::mcpcfg` finds, resolves and edit-preserving-writes the `[mcp.<name>]` tables of every layer; `mcpimport` reads Codex, opencode and Endurance. The server ops `mcp.server.get|set|remove`, `mcp.import.list|run` and `aclp.server.add|remove` write the file, then `location.reload` semantics apply: `Servers::apply` starts, restarts or stops only the servers whose config changed, and a stdio child dies with its process group. A typed secret is stored under `<data>/credentials` (0600) and the table holds `${file:PATH}`.
- `mcp.list` reports each server's state, transport label, tool count, prompt tokens and the first 20 tool names; servers that are configured but not running (disabled, or from an untrusted layer) are listed with the reason. `experimental.mcp.connect` and `experimental.mcp.disconnect` act on one server: a disconnect aborts its connection task, kills a stdio child's process group and drops its tools from the next request; a connect or a retry of a failed server starts it again and reports a new failure once. The live `mcp.failed` event reaches the TUI as `session.mcp.failed`, shown once per server and session.
- Revisions: a server is probed with `server/discover`, carrying the 2026-07-28 per-request `_meta` (protocol version, client info, empty capabilities). A discover result, or a 2026-07-28 protocol error such as `UnsupportedProtocolVersionError`, marks a modern server. Any other answer, or silence, marks a legacy one, which gets the `initialize` handshake (2025-11-25 down to 2025-03-26) on the same connection. A failed connection, or over HTTP a 401, 403, 407 or 429, ends the connect instead. The era holds for the connection, and `plasma doctor` shows it per server.
- 2026-07-28 over HTTP: every POST carries `MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name` for `tools/call` and an `Mcp-Param-<name>` header for each `x-mcp-header` parameter (a tool with an invalid annotation is left out). There is no session, no GET stream and no DELETE. A `HeaderMismatch` error re-lists the tools and retries the call once. List changes arrive on a `subscriptions/listen` stream (tools only, when the server advertises `tools.listChanged`), reopened with a growing pause and a re-list after a drop.
- A result without `resultType` counts as `complete`. An `input_required` result, where a server asks for sampling, elicitation or roots, is a tool error naming what it asked for; no such client capability is ever declared.
- A remote server that answers 401 shows as `needs auth`; `plasma mcp login <name>` (or `l` in `/mcp`) runs the OAuth authorization-code flow with PKCE, discovery (RFC 9728, RFC 8414) and dynamic client registration, with a loopback redirect. Tokens live in `<data>/credentials/mcp-oauth-<name>.toml` (0600), refresh one caller at a time (a rotated refresh token is saved before it is used again, and a transient failure keeps the login), and a rejected refresh token returns the server to `needs auth`.
- Before each turn the kernel waits at most 2 seconds for servers still connecting; a slower one joins a later turn. When the set of tools changed since the session last looked, the next request carries a synthetic message naming what joined or left (`MCP tools changed. files: +mcp__files__write; git disconnected: -mcp__git__log.`), so the model learns of it without rewriting earlier turns.
- Not implemented: resources, prompts, sampling, roots, elicitation, tasks, reconnecting a server that died on its own (`/mcp` connects it again by hand).

| ACLP event | Emitted at |
| --- | --- |
| `session.started` / `session.ended` | `Kernel::create` / `Kernel::delete` |
| `input.submitted` (guarded) | turn start, before the prompt enters history; `structuredContent` is the session's place: `{cwd, root, repo, branch, date}` (`root`, `repo` and `branch` only inside a git repository with a branch checked out), plus `origin: {synthetic, source, description}` when Plasma, not the user, wrote the input (such as a task notification) |
| `run.started` / `run.finished` | turn start / turn end (`run_id` is the turn id) |
| `run.cancellation.requested` | `Kernel::interrupt` |
| `model.requested` (guarded) / `model.finished` | before / after each step's provider call |
| `model.changed` | `Kernel::set_model` |
| `tool.requested` (guarded) / `tool.started` / `tool.finished` | each tool call |
| `permission.requested` (guarded) / `permission.resolved` | a tool's permission ask |
| `interaction.requested` / `interaction.resolved` | the question tool |
| `error.occurred` | a failed step or turn |
| `workspace.changed` | `Kernel::create` (`opened`) and `Kernel::move_to` (`updated`): the git root, else the directory, as a `file://` URI, named by the repo or folder |
| `run.finishing`, `run.paused`, `run.resumed`, `context.*`, `catalog.changed`, `agent.*`, `handoff.*`, `message.*`, `tool.batch.finished`, `plan.updated`, `task.*`, `resource.changed`, `configuration.changed`, `notification.created` | not emitted yet |

## Skills (Rust)

`plasma_kernel::skill` parses and expands `SKILL.md`. `skills` scans the [skill roots](settings.md#skills) (personal, project, commands, plugins) and `build` turns the scan into an index: built-in skills, then each source in precedence order, a name an earlier skill owns skipping the later one, aliases and bare plugin names going only to names nothing else uses. A scan reads only regular files up to 1 MiB, follows each real folder once and stops at fixed entry, file and byte limits; it reads what you own (personal skills, commands, plugins) before project skills, sorts each listing, and skips a folder too long to list, so a repository cannot starve your own skills. It records every file and folder it read (`.git` by existence only); `Kernel::skills` keeps the index per session directory and rebuilds it only when one of them changed. Plugin agents ride along in the index and join `Kernel::agent_defs`.

- `session.command` resolves the skill (by name or alias, ignoring case, user-invocable only) at admission and queues it like a prompt (`prompt.queued` carries `command: {name, args}` with the canonical name, so a restart requeues it). It never steers a running turn. The kernel resolves the name again when the queued skill expands. A restart while a skill is still expanding records `skill.failed` (reason `restart`) and does not resume the model on the unexpanded command: its inline commands may already have run, and the input is marked rejected (reason `restart`) so the command can be sent again.
- At turn start the typed `/name args` is the user message. The skill's inline commands, found in its raw text before substitution, run as `shell` calls through the `tool.requested` hook and the `tool.started` and `tool.finished` notifications, under the session's rules in a context that never asks (a call that would ask is refused), then the expansion is appended as a synthetic user message with `metadata.source = "skill"`. A refused or failed command fails the turn before the model runs. `allowed-tools` (of the skill and the skills it `uses`) adds allow rules that live in the session's run until its turn ends. The index is built off the async runtime when it is stale.
- With `[skills] model = true` and at least one model-loadable skill, the `skill` tool joins the cached prefix; its description lists the skills within 1% of the model's context window. Otherwise the prefix is byte-identical to a kernel without skills. The tool runs the same expansion and the same non-prompting commands.

## Rust server and `plasma` (Rust)

`crates/plasma-cli` builds `plasma`, which attaches to a persistent background server running the kernel and `crates/plasma-server`, or starts one, and spawns `plasma-tui` (next to the binary, or `PLASMA_TUI_BIN`) with the stdin handshake. No Bun is involved.

- The server answers the operations in `plasma_protocol::OPERATIONS` with the status codes the client expects; routing reads that table, so a path cannot drift from the client. Deferred operations, and kept ones the kernel cannot serve yet (workflow save and step skip, shell, move, inbox cancel, diff), answer 404 with a reason.
- One SSE stream per connection. `server.connected` comes first. `GET /api/event?after=<stream_seq>` (or `Last-Event-ID`) replays durable events after the cursor, each frame carrying `id: <stream_seq>`, then continues live without a gap or duplicate; a cursor the store no longer holds, or a lagging subscriber, gets `stream.reset` and the client refetches. Live deltas are never replayed.
- Kernel events are translated to the protocol's `session.*`, `permission.*` and `form.*` events; a question tool call is a form with one field per question.
- A question has a stable id and a durable record: `request.opened` carries `blocking` and its turn, and the events after it (`request.resolved`, `turn.finished`, the asking subagent's task ending) give its status: open, answered, cancelled or expired. A blocking question waits in its tool call. With `blocking: false` the tool returns `Posted as question <id>` at once and the turn goes on; `Kernel::answer_question` delivers the validated answer once, by id, as a synthetic message to the session that asked (a child session included), and a late reply is refused with 409 and reaches no session. `question.list`, `question.reply` and `question.cancel` serve every session by id; the in-session form uses the same id path.
- `plasma` reads `config.toml` from every `.plasma/` layer, `~/.plasma` first, cells from `~/.config/plasma/cells`, and stores `kernel.db`, `credentials/` and `server.toml` under `~/.local/share/plasma`:

  ```toml
  model = "anthropic/claude-sonnet-5-5"   # or PLASMA_MODEL
  # system = "..."                       # replaces the short built-in prompt

  [[rule]]
  tool = "shell"                         # a tool name or "*"
  pattern = "git status*"
  action = "allow"                       # allow, ask or deny; deny wins
  ```

- The server is its own process, detached with `setsid`, or on Windows with creation flags, see [platforms](platforms.md) (no controlling terminal, stdin null, output to `log/server.log`), so ending the TUI by any means leaves it and its running turns up. A launcher reads `server.toml` (0600: `url`, `pid`, `password`, `yolo`, `exe`, `started`), attaches when the pid is alive and `/api/info` answers, else starts one. Simultaneous launchers each start a candidate; the store lock lets one win and the others attach to it. `plasma stop` signals the registered pid. Config is read at server start; `plasma stop` then `plasma` applies a change.
- The server's blocking reads hold at most 8 connections at once. After an `accept` error, such as running out of file descriptors, it waits 10 ms, doubling to 1 s, and logs only the first error of a burst and its recovery.
- `plasma serve [--port n]`, `plasma stop`, `plasma login chatgpt`, `plasma logout chatgpt` and `plasma doctor` cover the headless server, the subscription login and diagnostics.

## Platforms

Linux, macOS and Windows differences, and how to test Linux from a Mac, are in [platforms](platforms.md).

## System stats (Rust TUI)

The status bar reserves low-priority, right-aligned space for host-wide CPU and RAM
utilization and available bytes on the workspace filesystem. The TUI samples every
five seconds off the render path, with bounded output and a three-second deadline.
Linux uses interval CPU counters and `MemAvailable`; macOS uses the second `top`
sample and subtracts free, inactive and speculative pages from physical RAM. Disk
figures use binary units. Readings are estimates of utilization, not memory pressure
or resource-limit enforcement. Unknown values show `?`; samples expire after fifteen
seconds or a workspace change. Narrow terminals drop disk, RAM, then CPU before
essential session status. These observations never enter the transcript, persisted
session history or model context and require no provider calls or server operations.

Claude Code CLI/backend integration is explicitly deferred, not part of this work.
Plasma keeps its native kernel agent loop and supports Anthropic API-compatible
endpoints through configured providers; a Claude consumer subscription is not API
billing. No Claude Code subprocess backend is being enabled.

## Resource warnings (Rust)

`crates/plasma-kernel/src/resources.rs` keeps agents from running a host out of disk or memory. `plasma serve` calls `Kernel::resources_tick` every 30 s off the async runtime: `statvfs` (Windows: `GetDiskFreeSpaceEx`) on the data dir and on each distinct volume (by device id; on Windows, by drive) of a session with a running turn, and available memory (none on Windows). Each resource is a level with hysteresis (low below its threshold, clear above 1.2 times it) and an episode number that grows when it enters low and when its free amount halves since the last warning. A turn also reads, at its start, the volume of its directory and the data dir when no level covers them yet, so a session on a new volume is told at its first step, not after the next tick.

- Injection reuses the per-step synthetic message of change reminders and MCP notes (`turn.rs`): before each model call a session reads the low resources whose episode it has not read yet, as one user message (part id `resources:0`) in its own log, with a `resources.noted` event beside it that carries each note's resource key and free amount. The log carries both, so replay and a restart's rebuilt history include the note. While nothing is low, or `[resources] enabled = false`, the per-step check is one atomic load: no lock, I/O or allocation.
- Read-once state is in memory per session. The first time a session meets a low resource after a restart, its `resources.noted` events are read back: a resource whose last note reported less than twice what is free now stays told, so a restart does not repeat a note until the amount halves.
- The low set also goes out as the live `resources.updated` kernel signal, sent as the SSE event `server.resources` and repeated after `server.connected` to a client that attaches while a resource is low. The TUI keeps the texts in `AppState::resources` for the status line.
- Debug builds read `PLASMA_TEST_RESOURCES_FILE` (JSON `{"disk": {"free", "total", "place"}, "memory": {"available", "total"}}`, either part optional) in place of the real readings and `PLASMA_TEST_RESOURCES_INTERVAL_MS` for the interval.

## Context window (Rust)

`crates/plasma-kernel/src/compact.rs` and `history.rs` keep long sessions inside the window and cheap per step.

- Compaction: after a step whose input (uncached plus cache read and write) leaves less than the compaction buffer free below the window (`[compaction] buffer`, a token count or a percentage; default 33,000: a 20,000-token output reserve plus 13,000), one summary call runs with the step's own system prompt and tools, so the cached prefix applies. Its sections are goal, decisions, files touched, current state, open tasks and next step. The summary is a durable `session.compacted` event, projected as a `compaction` message; requests then start from the latest one: the system prompt, a user message carrying the summary, then the messages after it. The call's usage is a `step.started` / `step.finished` pair marked `compaction`, so totals and `plasma insights` count it. `/compact` (`session.compact`) queues the same call as a turn of its own. The window is the model's `context` from its cell or the built-in table, else 200k.
- Clearing: the newest 12 tool results stay whole. Claude models on the Anthropic wire get a server-side `context_management` edit (`clear_tool_uses_20250919`, trigger 20 tool uses, keep 12, and `clear_thinking_20251015` keeping every thinking block when thinking is on, so the cached prefix stays stable), because a client-side change to an earlier tool result invalidates every later signed thinking block on Claude 5.1+ models. Every other model has older results replaced client-side by `[output cleared: <tool> <subject>; re-run if needed]`, in batches of 8, so the cached prefix changes once per batch. `agent` and `question` results are never cleared.
- Unchanged reads: a full `read` whose output equals the newest full read of the same path, with no write or edit of that path since and still among the newest 12 results, returns `File unchanged since your read at step N; refer to that output.` Ranged reads and changed files read normally.

## Subagents and tasks (Rust)

A top-level session's model gets an `agent` tool (`description`, `prompt`, optional `run_in_background`, `model`). Each call starts a plain subagent: a child session (`parent_id` set) with the parent's tools and system prompt, and a task with no agent type. Omit `model` to inherit the parent's provider, model, and effort. Use `<cell>/<model>` (optionally `#<effort>`) to override; a configured cell can route model IDs outside its catalog. An unknown cell in a model-issued call inherits the parent; this fallback does not apply to operator or workflow overrides. The model neither sees nor picks agent types; an old call that still carries `subagent_type` runs a plain subagent.

- Agent types are user-invocable only. They are the built-in `harness-optimizer`, then markdown files with frontmatter (`name`, `description`, `tools`, `model`) from `agents/` in every `.plasma` layer from `~/.plasma` inward; a later file replaces an earlier type with the same name. An operator prompt to a top-level session that mentions `@name` of a type runs that type on the whole prompt instead of a model turn: the turn records one foreground `agent` call (description = the type) whose result the parent's model reads on its next turn. Such a prompt never steers a running turn; it waits for it. Workflow scripts may also name a type (`agent(prompt, {subagent_type})`).
- A type's `tools` limits the child using Plasma tool names, and a call to a tool outside the list fails as unknown. A `model` that is not `<cell>/<model>` inherits the parent's. The body is appended to the child's system prompt. Children get no `agent` tool.
- A foreground call waits up to 2 s for the child and returns its final answer as the tool result; an interrupt of the parent within that time cancels the child. A child still running after 2 s detaches: the call returns at once with `Task <id> ("<title>") is still running in the background; you will be notified when it finishes.`, the task becomes a background task, and an interrupt no longer reaches it. Stop it with `task.cancel` (`x` in the agents panel) or by deleting the parent. Under a stem run, and for a workflow's `agent()` call, a child never detaches: the call waits for it, and cancelling the turn or the run cancels it. The final answer is the closing text of the child's last turn, joined across output-limit continuations; narration before tool calls is left out, a last step with no text leaves the turn's last text, and a turn without text gives an empty answer. Background calls return at once; completion is announced as described under Task notifications. Deleting the parent cancels every running child.
- Every task change is a full `task.updated` snapshot on the parent's log (`plasma_kernel::fold_tasks`), served as `TaskInfo` by the task operations and the `task.updated` SSE event. A child's permission or question request opens in the child; its task shows `waiting` until it is answered. At open the kernel resumes each subagent task a previous process left running: its child continues the interrupted turn in the background and the parent is notified when it ends. Shell tasks and workflow `agent()` calls a restart interrupted end `cancelled` (a workflow runs those again when it resumes); `task.restart` runs a finished task again in its child session, in the background.
- Agent rows use a saved slug derived from the task description or the selected agent definition’s `name`. Resuming keeps that slug and adds a `resumed` badge. Slugs are display labels, not IDs.
- The kernel's read connections are bounded, because each holds two or three file descriptors and a swarm of subagents would otherwise open one per concurrent read until the process runs out. Eight stay idle and at most 16 are open; a read past that waits for one to return, as does one that cannot open a connection. On a multi-thread runtime the wait hands its worker to another thread.
- A task waits for its child's turn through a registry the store thread wakes at `turn.finished`, not through a bus receiver of its own, so an event costs one lookup however many children run. Measured on the ignored `swarm` test with 100, 500 and 1,000 background children, CPU per child stays flat (5 to 6 ms) where it grew with the swarm (7, 19 and 30 ms) when each waiter held a receiver and a copy of every event.
- Subagent cap: `[agents] max_concurrent` limits how many child sessions run at once across every session; unset is unlimited. A child counts from its start to its end, foreground, detached or `run_in_background`, and the ones past the limit wait first come first served with the task `pending` and never fail. Cancelling a waiting task, or its parent, ends it without a turn. A child cannot start children, so a full cap cannot deadlock.

### Task notifications

When a background task (a `run_in_background` subagent, a background shell, or a workflow run) ends as completed, failed or cancelled, the kernel admits a synthetic user message to the parent session, so the model never polls. It holds one block per task: `<task-notification>task {id} "{title}" {status}\n{result or error}</task-notification>`, each result clipped to 4,000 characters with `(truncated, N more characters)`. A shell task's body is `exit N`, the last 40 lines and `full log: <path>`. The message carries `metadata {source: "task", task_id, status, tasks: [{id, attempt, status}]}` and the description `task {title} finished|failed|cancelled`, which the TUI shows as one line with the body behind a click or `ctrl+o`.

- Delivery: notes that arrive within 150 ms, or while an earlier notification still waits in the parent's queue, leave as one message. It is a steering job: an idle parent starts a turn (prompts the user queued first), a running parent takes it at the next step boundary. A batch that is only cancellations never starts a turn: an idle parent gets a transcript line, a running one takes it at the step boundary.
- Bounded wakeups: a session gets at most one notification message per 2 s, and a message holds at most 32,000 bytes. A larger backlog goes out as further messages, oldest first, one per interval, so a burst of N completions costs O(N / batch) parent turns. Every result is delivered, clipped as above; none is summarised away. A workflow run's note skips the wait. A batch that failed to queue is retried under its own request id, so it is never queued twice, and a read error never drops the backlog; only a deleted session does.
- Recovery: the queued prompt's `metadata.tasks` is the durable marker. At open the kernel notifies each finished background task with no marker, in messages of the same bound, so a restart neither repeats nor drops one. The same holds for a run the `workflow` tool launched (older runs are left alone): its completed, failed or cancelled note is derived from the run's log and marked by the run id and attempt, and a run a restart paused gets a `paused` note naming the run id. These notes carry `cascade`, so their turn is opted in. Deleted sessions get none.
- Background shell: `shell` takes `run_in_background`. Permission rules apply at start as for a foreground call. The command runs in its own process group with no default timeout (a `timeout` argument is honoured), writes `<data>/tasks/<task id>.log` (capped at 5 MB), and appears as a task of kind `shell` in `task.list` and `/tasks`. `task.cancel`, deleting the session or stopping the server kills the group; a TUI exit does not. The call returns `Running in the background as task <id>. You will be notified when it finishes; do not poll with sleep. To wait now, call shell with wait: <seconds>.`
- Foreground grace: a model shell without `run_in_background` waits up to 30 s (`Config::shell_grace`) and returns its output as an ordinary call; an interrupt within that time kills it. A command still running then detaches as a background task with the same result text, and its `timeout` keeps counting. An operator's `!` command keeps the 2 s grace, so it frees the session sooner. 30 s covers what the sleep-polling transcript waited on (`sleep 20`, `sleep 25` between log reads of a `du` over a large tree) without holding a turn for a long build.
- Blocking wait: `shell` with `wait: <seconds>` (1 to 600, no `command`) blocks inside the turn. It returns at once with the finished note of any background task of the session whose note has not been delivered, and consumes it so it is not sent again. Otherwise it returns `still running after N s` with the last 40 lines of each running background task's log when the time is up, or `no background task is running`. An interrupt cancels it.
- Sleep guard: a foreground shell whose command is only `sleep N`, alone or before `&&` or `;` and a command, fails at once with a message to use `wait`, when N is 30 s or more and the session has a running background task, or when N is 5 s or more and the command reads a task log (`tasks/task_…`).
- A workflow `agent()` call starts its task as a foreground `agent` tool call does, but never detaches after 2 s.
- A workflow run's end is announced the same way, with the script's return value or error as the body.

## Workflow scripts (Rust)

`crates/plasma-workflow` runs workflow scripts (`export const meta = {...}` first, then plain JS with `agent`, `parallel`, `pipeline`, `phase`, `log`, `args`) on QuickJS (`rquickjs`), one thread per run. The kernel implements its `Runner`: each `agent()` call is a subagent of the session that started the run, and a `schema` call returns validated JSON (up to two correction retries).

- The `workflow` tool (`crates/plasma-kernel/src/workflow_tool.rs`) is offered only to a top-level session's turn whose prompt holds the word `cascade`; the kernel keeps that opt-in on the queued prompt and the turn, and injects a note at the turn's start. See [workflows](workflows.md#cascade).
- Definitions are the built-in `ultra`, then `workflows/*.js|ts` in every `.plasma` layer from `~/.plasma` inward; a later name replaces an earlier one. A file that is not plain JavaScript is rejected with the parse error.
- A run's events live under the run ID; the session log only holds a `session.workflow.linked` event. `workflow.started` stores the script, so resume and retry work after a restart. Every finished `agent()` call is journaled by a hash of its prompt and cache-relevant options; resume (paused) and retry (failed or cancelled) replay finished calls and run the rest again. Pause takes effect at the next `agent()` boundary; cancel stops in-flight agents. Runs a previous process left running open as paused with the reason "The server restarted while the workflow ran".
- `plasma_workflow::fold` projects the events into the protocol's `Workflow.Run` / `Workflow.Step`; the SSE stream folds the run on each workflow event and sends `workflow.run.updated` plus `workflow.step.updated` for the steps that event touched.
