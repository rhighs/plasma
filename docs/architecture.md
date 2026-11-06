# Architecture

```
┌───────────────────────────────┐  HTTP + SSE  ┌──────────────┐        ┌──────────────────────────────────────┐
│ TUI (Rust, inline viewport)   │ ───────────▶ │ server       │ ─────▶ │ core                                 │
│ crates/plasma-tui          │ ◀─────────── │ packages/    │        │ packages/core                        │
│   terminal · keys · render    │    events    │ server       │        │ sessions · agents · tools · MCP ·    │
│ crates/plasma-tui-core     │              │ (HttpApi)    │        │ permissions · providers · storage    │
│   AppState reducer            │              └──────▲───────┘        └───────────────┬──────────────────────┘
│ crates/plasma-protocol │                     │                                │ packages/ai (model transports)
│   hand-written HTTP/SSE       │                     │                                ▼
└───────────────▲───────────────┘                     │              SQLite (~/.local/share/plasma/plasma-<channel>.db)
                │ spawned with a stdin handshake      │
        packages/cli (tui-process.ts)      packages/client (generated from packages/protocol)
```

`packages/cli` is a launcher. `plasma` finds or starts one local background server (the "service") and then spawns the Rust client, `plasma-tui`, through `packages/cli/src/tui-process.ts`:

1. The CLI resolves the binary. `PLASMA_TUI_BIN` wins. Next is the installed `plasma-tui` next to the `plasma` executable (or `packages/cli/dist/plasma-tui` for a source run). Last, with `PLASMA_TUI_DEV=1`, the workspace build in `target/release` or `target/debug`. A missing binary is a startup error with build instructions. The CLI never falls back to another client.
2. It runs `plasma-tui --version` and requires the version it was built for (`TUI_CLIENT_VERSION`, `CLIENT_VERSION` in `crates/plasma-tui/src/wiring.rs`).
3. It spawns the client with an inherited terminal. It writes one JSON handshake line to the client's stdin and closes stdin. The handshake carries the endpoint and its basic-auth credentials, the registration file, the launch arguments (`--continue`, `--session`, `--prompt`) and an optional reload state. The password never appears in argv, and `PLASMA_PASSWORD` is removed from the child environment.
4. The client reads the handshake, moves terminal input back onto stdin, and owns the terminal until it restores it on quit, panic or signal.
5. The CLI treats exit code 75 as a reload request: it reads the reload state from the file named in `PLASMA_TUI_RELOAD_STATE` and launches the client again. The Rust v1 client never requests a reload itself. The CLI also stops the client when an installed replacement binary appears, then relaunches it.

`plasma serve` runs only the server. `plasma run` is a headless client.

Dependency direction:

- TypeScript (import-boundary tests): `schema → core, protocol → server`. `client` depends only on `schema` and `protocol`.
- Rust (Cargo): `plasma-protocol → plasma-tui-core → plasma-tui`. The crates depend on no workspace package. The TUI reaches the server only through `plasma-protocol`, a hand-written client that follows `packages/protocol/openapi.json`. `crates/plasma-protocol/tests/contract.rs` fails when an operation the client calls loses its id, method, path, a parameter, a request field or a required response field in that document.
- Configuration: the Rust client reads the CLI-owned `cli.json` and never writes it. Its own state is in `state.json`. See [settings](settings.md).

## Ownership

| Concern | Owner | Notes |
|---|---|---|
| Sessions | core `Session`, `SessionStore`, `SessionProjector` (global) | Durable prompt admission goes through `session_inbox`; the projector writes `session_message` rows. History reads cache decoded rows between steps (`session/history.ts`). |
| Execution | core `SessionExecution` + `SessionRunCoordinator` (process-global, keyed by Session ID) | One busy period per Session; interrupt is acknowledged immediately and settles asynchronously; a user stop or a declined permission releases the execution claim, a shutdown keeps it for restart recovery. |
| Codex and Claude harnesses | core `HarnessRuntime`, `HarnessController`, and contained process bridge | The server is the only process owner. It persists an external-harness snapshot and ordered replay log. The Rust TUI v1 has no harness flows; clients reach them through the generated client. Ambiguous delivery becomes `recovery-required`, never an automatic replay. See [server-owned harnesses](harnesses.md). |
| Model steps | core `SessionStep` / runner | One `llm.stream` per attempt. Streams carry an abort signal and fail after the provider's `chunkTimeout` (otherwise `PLASMA_STREAM_IDLE_TIMEOUT_MS`, default 10 min) without data, or after the provider's `timeout` in total; either failure feeds the retry and continuation policy. |
| Tasks | core `Task` (global, `task` table) + `TaskRunner` (per location) | Every subagent, workflow task and teammate is a task row with a status; `TaskRunner` is the only launcher, wraps the child Session in a `Job`, applies timeouts, worktree isolation (kept whenever it has changes) and settles the task. Parent interrupt cascades to foreground children. |
| Workflows | core `Workflow` + `WorkflowStore` (global, `workflow_run` / `workflow_step` tables) | Scripts from built-ins, `~/.config/plasma/workflows` and `.plasma/workflows`. Each step is journaled with an input fingerprint; resume and retry replay completed steps. One active or paused run per Session; runs still running at boot are marked paused. |
| Mailbox and teams | core `Mailbox`, `Team` (global) | Durable messages with read times, delivered to idle Sessions as synthetic prompts; teams are explicit (`team_spawn`). |
| Hooks | core `LifecycleHooks` + hooks plugin | Config `hooks` commands on workflow, task, tool, model, compaction and idle events; they can block or add context. |
| Permissions and questions | core `Permission`, `Form` (per location) | Server-owned pending state; the TUI shows it in the request zone and reads it again on reconnect. Answers are idempotent by request ID. Waits never expire through inactivity; a server restart resumes the Session, which re-asks. |
| MCP | core `Mcp` + `McpShared` | Servers from the global config run once per server process and are shared by every location; project servers run per location. stdio children run in their own process group, retry timed-out cold starts, and are closed concurrently within the shutdown grace. |
| Providers and models | core `Provider`, `Model`, `ModelsDev` (per location) + `packages/ai` | Catalog from a bundled models.dev snapshot; network refresh is opt-in. |
| Storage | core `Database` (global) | Bun SQLite in WAL mode with a bounded WAL; one server process holds an exclusive lock on the database file. Migrations in `core/src/database/migration`. Tool output larger than 50 KB / 2000 lines is truncated in context and stored under `tool-output/` for 7 days. `plasma db vacuum` and `plasma session prune` are explicit maintenance commands. |
| Undo | core `Snapshot` + `SessionRevert` | Private git repositories under `<data>/snapshot` record each step; reverts serialize with prompt admission and never overwrite files changed after the turn. Unreferenced snapshots past the retention window are pruned. |
| Locations | core `LocationServiceMap` + `LocationActivity` | Per-directory service graphs; idle graphs are evicted after 60 minutes unless they own running Sessions. |

"Per location" services are instantiated once per project directory; "global" services once per server process.

## Session data flow

1. The TUI posts a prompt (`POST /api/session/:id/prompt`) with a stable client message ID and shows it at once as a local row → server `session.prompt` → core admits it into `session_inbox` and wakes execution. The admitted inbox item replaces the local row. A rejection becomes a transcript row, and `ctrl+r` submits that prompt again.
2. The coordinator starts a drain. The runner delivers inbox items, assembles instructions, history and tools, and streams one model step.
3. Stream events are published on the bus. The projector turns them into `session_message` updates. The server's event feed forwards events over SSE to the TUI, where `plasma-protocol` decodes them and the `AppState` reducer in `plasma-tui-core` applies them. The reducer is the only writer of client state. It also reduces the `session.status` and `session.idle` events to show which sessions are running.
4. The renderer commits finished blocks to the terminal's scrollback once and keeps live blocks in the inline viewport (see [the terminal interface](tui-interfaces.md)).
5. Tool calls run inside the step. Permission checks create pending requests, which the TUI answers from its request zone.
6. When the context nears the model window, compaction writes a checkpoint. History reads start at the latest completed checkpoint, and older rows stay in the database.
7. On a disconnect, the TUI adds a `connection lost; reconnecting` notice and freezes its timers. On reconnect, it reads the active session, its messages and the other state that missed events could have changed. Startup uses the same path.

Harness-backed sessions use a separate external-process path: clients create or control them through the typed server
contract, then reconcile from a server snapshot plus ordered replay cursor. They never inherit the native runner's
restart behavior, because an external CLI may have received work just before a server loss.

## Provider cells (Rust)

`crates/plasma-provider` is the Rust inference layer for the kernel rewrite. It has no kernel or store dependency.

- One request shape (`ModelRequest`: system, messages of text, reasoning, tool-call and tool-result parts, tools as JSON Schema, max tokens, effort) and one stream of `Delta` values (text, reasoning, signature, tool start/args/end, one `Usage`, one `Finish`). A stream ends after `Finish` or its first typed `Error`. Tool `idx` is the call's ordinal in the response on every wire.
- Three wire adapters: Anthropic Messages, OpenAI Chat Completions and OpenAI Responses. The same logical response produces the same deltas on all three. `idle` bounds the wait for the response head and every chunk.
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

- A key comes from the cell's env var, else from `<cred_dir>/<cell name>`; it is never logged. `Auth::ChatGpt` cells use the ChatGPT subscription login (`login_url`, `callback`, `complete_login`); its token lives in `<cred_dir>/chatgpt.json` (0600) and refreshes on demand. Anthropic is API-key only.

## Kernel hooks and ACLP (Rust)

`crates/plasma-kernel` emits its lifecycle as ACLP standard events (`aclp::events` params from `superaligned-to/aclp-rs`). Native policies and ACLP endpoints attach through one `Hook` trait keyed by the event method.

- At the four guarded boundaries (`input.submitted`, `model.requested`, `tool.requested`, `permission.requested`), request hooks run in order before the kernel continues. A deny stops the chain and beats any earlier allow. A tool-argument rewrite feeds the next hook and is what runs. Permitted effects: `input.submitted` deny, context or title; `model.requested` deny or context (appended to the system prompt for that call); `tool.requested` deny or rewrite; `permission.requested` allow or deny, answered without asking the operator. Other outcomes are ignored.
- Each non-noop outcome is one durable `hook.decision` event with method, run, actor (policy name or endpoint URL) and revision.
- A native hook that errs or misses `hook_deadline` (50 ms) is skipped and reported live as `hook.skipped`. An ACLP request that fails, times out or returns an invalid result denies, as the protocol requires.
- Notification hooks drain a bounded queue each (`hook_queue`); overflow and failed deliveries count in `Kernel::hook_drops`.
- ACLP bindings come from `Config::aclp`: `{ event, url, delivery = "request" | "notification", deadline_ms, version }`. Request delivery is accepted only for guarded events. Result contract (`result_schema`): `{ decision?: "allow" | "deny", reason?, arguments?, context? }`; `{}` is a no-op.
- Native policy `title` titles an untitled session from its first prompt line, with no model call. Permission rules stay in `plasma-tools`, where subjects are resolved.

| ACLP event | Emitted at |
| --- | --- |
| `session.started` / `session.ended` | `Kernel::create` / `Kernel::delete` |
| `input.submitted` (guarded) | turn start, before the prompt enters history |
| `run.started` / `run.finished` | turn start / turn end (`run_id` is the turn id) |
| `run.cancellation.requested` | `Kernel::interrupt` |
| `model.requested` (guarded) / `model.finished` | before / after each step's provider call |
| `model.changed` | `Kernel::set_model` |
| `tool.requested` (guarded) / `tool.started` / `tool.finished` | each tool call |
| `permission.requested` (guarded) / `permission.resolved` | a tool's permission ask |
| `interaction.requested` / `interaction.resolved` | the question tool |
| `error.occurred` | a failed step or turn |
| `run.finishing`, `run.paused`, `run.resumed`, `context.*`, `catalog.changed`, `agent.*`, `handoff.*`, `message.*`, `tool.batch.finished`, `plan.updated`, `task.*`, `workspace.changed`, `resource.changed`, `configuration.changed`, `notification.created` | not emitted yet |

## Rust server and `plasma` (Rust)

`crates/plasma-cli` builds `plasma`, which runs the kernel and `crates/plasma-server` in one process and spawns `plasma-tui` (next to the binary, or `PLASMA_TUI_BIN`) with the stdin handshake. No Bun is involved.

- The server answers the operations in `plasma_protocol::OPERATIONS` with the status codes the client expects; routing reads that table, so a path cannot drift from the client. Deferred operations, and kept ones the kernel cannot serve yet (workflow save and step skip, shell, move, inbox cancel, diff), answer 404 with a reason.
- One SSE stream per connection. `server.connected` comes first. `GET /api/event?after=<stream_seq>` (or `Last-Event-ID`) replays durable events after the cursor, each frame carrying `id: <stream_seq>`, then continues live without a gap or duplicate; a cursor the store no longer holds, or a lagging subscriber, gets `stream.reset` and the client refetches. Live deltas are never replayed.
- Kernel events are translated to the protocol's `session.*`, `permission.*` and `form.*` events; a question tool call is a form with one field per question.
- `plasma` reads `~/.config/plasma/config.toml` (the TypeScript `plasma.jsonc` is not read), cells from `~/.config/plasma/cells`, and stores `kernel.db`, `credentials/` and `server.json` under `~/.local/share/plasma`:

  ```toml
  model = "anthropic/claude-sonnet-4-5"   # or PLASMA_MODEL
  # system = "..."                       # replaces the short built-in prompt

  [[rule]]
  tool = "shell"                         # a tool name or "*"
  pattern = "git status*"
  action = "allow"                       # allow, ask or deny; deny wins
  ```

- A second `plasma` on the same data directory finds the store locked and attaches its TUI to the first process's server through `server.json` (0600, removed on exit).
- `plasma serve [--port n]`, `plasma login chatgpt`, `plasma logout chatgpt` and `plasma doctor` cover the headless server, the subscription login and diagnostics. `script/smoke/plasma-rust-smoke.py` is the PTY smoke for this path.

## Subagents and tasks (Rust)

A top-level session's model gets an `agent` tool (`subagent_type`, `description`, `prompt`, optional `run_in_background`, `model`). Each call starts a child session (`parent_id` set, `agent` = the type) and a task.

- Agent types are the built-ins `general-purpose` and `explore` (read, glob, grep), then markdown files with frontmatter (`name`, `description`, `tools`, `model`) from `~/.config/plasma/agents`, `.claude/agents` and `.plasma/agents`; a later file replaces an earlier type with the same name. Claude Code tool names map onto Plasma's (`Bash` is `shell`). A `model` that is not `<cell>/<model>` inherits the parent's. The body is appended to the child's system prompt. Children get no `agent` tool, and a call to a tool outside the child's list fails as unknown.
- Foreground calls wait and return the child's final answer as the tool result; interrupting the parent cancels the child. Background calls return the task id at once; on completion a `<task-notification>` prompt is queued on the parent. Deleting the parent cancels every running child.
- Every task change is a full `task.updated` snapshot on the parent's log (`plasma_kernel::fold_tasks`), served as `TaskInfo` by the task operations and the `task.updated` SSE event. A child's permission or question request opens in the child; its task shows `waiting` until it is answered. Tasks a previous process left running end `cancelled`; `task.restart` runs one again in its child session, in the background.
- `Kernel::run_agent` is the same path as a foreground call, for the workflow runtime.

## Workflow scripts (Rust)

`crates/plasma-workflow` runs Claude Code-style scripts (`export const meta = {...}` first, then plain JS with `agent`, `parallel`, `pipeline`, `phase`, `log`, `args`) on QuickJS (`rquickjs`), one thread per run. The kernel implements its `Runner`: each `agent()` call is a `run_agent` subagent of the session that started the run, and a `schema` call returns validated JSON (up to two correction retries).

- Definitions are the built-in `ultra`, then `~/.config/plasma/workflows/*.js|ts`, then `.plasma/workflows/*.js|ts`; a later name replaces an earlier one. A file that is not plain JavaScript is rejected with the parse error.
- A run's events live under the run ID; the session log only holds a `session.workflow.linked` event. `workflow.started` stores the script, so resume and retry work after a restart. Every finished `agent()` call is journaled by a hash of its prompt and cache-relevant options; resume (paused) and retry (failed or cancelled) replay finished calls and run the rest again. Pause takes effect at the next `agent()` boundary; cancel stops in-flight agents. Runs a previous process left running open as paused with the reason "The server restarted while the workflow ran".
- `plasma_workflow::fold` projects the events into the protocol's `Workflow.Run` / `Workflow.Step`; the SSE stream folds the run on each workflow event and sends `workflow.run.updated` plus `workflow.step.updated` for the steps that event touched.
