# Architecture

```
┌──────────────┐   typed HTTP + SSE    ┌──────────────┐        ┌──────────────────────────────────────┐
│ TUI          │ ────────────────────▶ │ server       │ ─────▶ │ core                                 │
│ packages/tui │ ◀──────────────────── │ packages/    │        │ packages/core                        │
│ (renderer +  │   events, snapshots   │ server       │        │ sessions · agents · tools · MCP ·    │
│  controller) │                       │ (HttpApi)    │        │ permissions · providers · storage    │
└──────┬───────┘                       └──────────────┘        └───────────────┬──────────────────────┘
       │ packages/client (generated from packages/protocol)                    │ packages/ai (model transports)
       ▼                                                                       ▼
   TUI state store (client/src/solid)                               SQLite (~/.local/share/supercode/supercode-<channel>.db)
```

`packages/cli` is a thin launcher. `supercode` finds or starts one local background server (the "service"), then runs the TUI against it over the client. `supercode serve` runs only the server; `supercode run` is a headless client.

Dependency direction (enforced by import-boundary tests): `schema → core, protocol → server`; `client` depends only on `schema` and `protocol`; the TUI talks to the server only through `client`.

## Ownership

| Concern | Owner | Notes |
|---|---|---|
| Sessions | core `Session`, `SessionStore`, `SessionProjector` (global) | Durable prompt admission goes through `session_inbox`; the projector writes `session_message` rows. History reads cache decoded rows between steps (`session/history.ts`). |
| Execution | core `SessionExecution` + `SessionRunCoordinator` (process-global, keyed by Session ID) | One busy period per Session; interrupt is acknowledged immediately and settles asynchronously; a user stop or a declined permission releases the execution claim, a shutdown keeps it for restart recovery. |
| Codex and Claude harnesses | core `HarnessRuntime`, `HarnessController`, and contained process bridge | The server is the only process owner. It persists an external-harness snapshot and ordered replay log; TUI and GUI use the generated client only. Ambiguous delivery becomes `recovery-required`, never an automatic replay. See [server-owned harnesses](harnesses.md). |
| Model steps | core `SessionStep` / runner | One `llm.stream` per attempt. Streams carry an abort signal and fail after the provider's `chunkTimeout` (otherwise `SUPERCODE_STREAM_IDLE_TIMEOUT_MS`, default 10 min) without data, or after the provider's `timeout` in total; either failure feeds the retry and continuation policy. |
| Tasks | core `Task` (global, `task` table) + `TaskRunner` (per location) | Every subagent, workflow task and teammate is a task row with a status; `TaskRunner` is the only launcher, wraps the child Session in a `Job`, applies timeouts, worktree isolation (kept whenever it has changes) and settles the task. Parent interrupt cascades to foreground children. |
| Workflows | core `Workflow` + `WorkflowStore` (global, `workflow_run` / `workflow_step` tables) | Scripts from built-ins, `~/.config/supercode/workflows` and `.supercode/workflows`. Each step is journaled with an input fingerprint; resume and retry replay completed steps. One active or paused run per Session; runs still running at boot are marked paused. |
| Mailbox and teams | core `Mailbox`, `Team` (global) | Durable messages with read times, delivered to idle Sessions as synthetic prompts; teams are explicit (`team_spawn`). |
| Hooks | core `LifecycleHooks` + hooks plugin | Config `hooks` commands on workflow, task, tool, model, compaction and idle events; they can block or add context. |
| Permissions and questions | core `Permission`, `Form` (per location) | Server-owned pending state; the TUI renders it and re-fetches on reconnect. Waits never expire through inactivity; a server restart resumes the Session, which re-asks. |
| MCP | core `Mcp` + `McpShared` | Servers from the global config run once per server process and are shared by every location; project servers run per location. stdio children run in their own process group, retry timed-out cold starts, and are closed concurrently within the shutdown grace. |
| Providers and models | core `Provider`, `Model`, `ModelsDev` (per location) + `packages/ai` | Catalog from a bundled models.dev snapshot; network refresh is opt-in. |
| Storage | core `Database` (global) | Bun SQLite in WAL mode with a bounded WAL; one server process holds an exclusive lock on the database file. Migrations in `core/src/database/migration`. Tool output larger than 50 KB / 2000 lines is truncated in context and stored under `tool-output/` for 7 days. `supercode db vacuum` and `supercode session prune` are explicit maintenance commands. |
| Undo | core `Snapshot` + `SessionRevert` | Private git repositories under `<data>/snapshot` record each step; reverts serialize with prompt admission and never overwrite files changed after the turn. Unreferenced snapshots past the retention window are pruned. |
| Locations | core `LocationServiceMap` + `LocationActivity` | Per-directory service graphs; idle graphs are evicted after 60 minutes unless they own running Sessions. |

"Per location" services are instantiated once per project directory; "global" services once per server process.

## Session data flow

1. The TUI posts a prompt → server `session.prompt` → core admits it into `session_inbox` and wakes execution.
2. The coordinator starts a drain; the runner delivers inbox items, assembles instructions + history + tools, and streams one model step.
3. Stream events are published on the bus; the projector turns them into `session_message` updates; the server's event feed forwards them to the TUI, which updates its store.
4. Tool calls run inside the step; permission checks create pending requests that the TUI answers.
5. When the context nears the model window, compaction writes a checkpoint; history reads start at the latest completed checkpoint while older rows stay in the database.

Harness-backed sessions use a separate external-process path: clients create or control them through the typed server
contract, then reconcile from a server snapshot plus ordered replay cursor. They never inherit the native runner's
restart behavior, because an external CLI may have received work just before a server loss.
