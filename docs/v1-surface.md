# Plasma v1 surface

The checked parity manifest for the Rust rewrite. Every operation exported by
`plasma-protocol`, every TUI command in `plasma-tui-core`, and every event the
TUI reducer handles appears exactly once across the kept and deferred tables.

The Rust build serves the kept operations and events. Deferred items stay in the
client until U8, where they are deleted together with their TUI call sites. A
deferred item is never a runtime feature flag: it is either present in v1 or gone.

U8 consolidates duplicate list and definition operations; this manifest records
intent and coverage, not the final path names of the simplified API.

Guidelines applied: `general/rust` (`GEN-RS-001`–`GEN-RS-020`),
`general/engineering-practices`, `general/code-style`. Resolved pack
`d945fb88b9a49cf4b1d1c9f222e0e71ea11d06c127f62f2be003796865b0d4a6`
(52 rules) against catalogue commit `b2d438b9153bcfbeda1407b70e082da1164b3cde`.

## Kept HTTP operations

| Operation | Method | Path |
| --- | --- | --- |
| `server.info` | GET | `/api/info` |
| `mermaid.render` | POST | `/api/mermaid` |
| `config.get` | GET | `/api/config` |
| `location.get` | GET | `/api/location` |
| `vcs.get` | GET | `/api/vcs` |
| `location.reload` | POST | `/api/location/reload` |
| `session.list` | GET | `/api/session` (`tree=true` includes child sessions and their ancestors; active attachments carry `resumedParentID`) |
| `session.create` | POST | `/api/session` |
| `session.active` | GET | `/api/session/active` |
| `session.get` | GET | `/api/session/{sessionID}` |
| `session.contextBreakdown` | GET | `/api/session/{sessionID}/context/breakdown` |
| `session.tools` | GET | `/api/session/{sessionID}/tools` |
| `session.message.list` | GET | `/api/session/{sessionID}/message` |
| `session.prompt` | POST | `/api/session/{sessionID}/prompt` |
| `session.input.get` | GET | `/api/session/{sessionID}/input/{requestID}` |
| `session.shell` | POST | `/api/session/{sessionID}/shell` |
| `session.switchModel` | POST | `/api/session/{sessionID}/model` |
| `session.interrupt` | POST | `/api/session/{sessionID}/interrupt` |
| `session.background` | POST | `/api/session/{sessionID}/background` |
| `session.permission.list` | GET | `/api/session/{sessionID}/permission` |
| `session.permission.reply` | POST | `/api/session/{sessionID}/permission/{requestID}/reply` |
| `session.form.list` | GET | `/api/session/{sessionID}/form` |
| `session.form.reply` | POST | `/api/session/{sessionID}/form/{formID}/reply` |
| `session.form.cancel` | DELETE | `/api/session/{sessionID}/form/{formID}` |
| `question.list` | GET | `/api/question` (open questions of every session, oldest first; each is a form whose `metadata` carries `kind`, `blocking`, `asked`, `status`, `sessionTitle`, `agent` and `subagent`) |
| `question.reply` | POST | `/api/question/{questionID}/reply` |
| `question.cancel` | DELETE | `/api/question/{questionID}` |
| `permission.request.list` | GET | `/api/permission/request` |
| `reference.list` | GET | `/api/reference` |
| `model.list` | GET | `/api/model` |
| `model.selection.get` | GET | `/api/model/selection` |
| `model.selection.set` | POST | `/api/model/selection` |
| `agent.list` | GET | `/api/agent` |
| `task.list` | GET | `/api/session/{sessionID}/task` |
| `task.get` | GET | `/api/task/{taskID}` |
| `task.cancel` | POST | `/api/task/{taskID}/cancel` |
| `task.restart` | POST | `/api/task/{taskID}/restart` |
| `workflow.list` | GET | `/api/session/{sessionID}/workflow` |
| `workflow.recent` | GET | `/api/workflow` |
| `workflow.definition.list` | GET | `/api/session/{sessionID}/workflow/definition` |
| `workflow.definition.source` | GET | `/api/session/{sessionID}/workflow/definition/{workflow}/source` |
| `workflow.start` | POST | `/api/session/{sessionID}/workflow` |
| `workflow.save` | POST | `/api/workflow/{runID}/save` |
| `workflow.get` | GET | `/api/workflow/{runID}` |
| `workflow.pause` | POST | `/api/workflow/{runID}/pause` |
| `workflow.resume` | POST | `/api/workflow/{runID}/resume` |
| `workflow.retry` | POST | `/api/workflow/{runID}/retry` |
| `workflow.cancel` | POST | `/api/workflow/{runID}/cancel` |
| `workflow.skip` | POST | `/api/workflow/{runID}/step/{stepID}/skip` |
| `vcs.status` | GET | `/api/vcs/status` |
| `fs.find` | GET | `/api/fs/find` |
| `event.subscribe` | GET | `/api/event` |
| `session.update` | PATCH | `/api/session/{sessionID}` |
| `session.synthetic` | POST | `/api/session/{sessionID}/synthetic` |
| `session.move` | POST | `/api/session/{sessionID}/move` |
| `session.retry` | POST | `/api/session/{sessionID}/retry` |
| `session.inbox.cancel` | DELETE | `/api/session/{sessionID}/inbox/{inboxID}` |
| `experimental.session.wait` | POST | `/api/experimental/session/{sessionID}/wait` |
| `session.diff` | GET | `/api/session/{sessionID}/diff` |
| `session.compact` | POST | `/api/session/{sessionID}/compact` |
| `integration.list` | GET | `/api/integration` |
| `integration.connect.key` | POST | `/api/integration/{integrationID}/connect/key` |
| `integration.custom.connect` | POST | `/api/integration/{integrationID}/connect/custom` |
| `integration.oauth.connect` | POST | `/api/integration/{integrationID}/connect/oauth` |
| `integration.oauth.status` | GET | `/api/integration/{integrationID}/connect/oauth/{attemptID}` |
| `integration.oauth.complete` | POST | `/api/integration/{integrationID}/connect/oauth/{attemptID}/complete` |
| `aclp.server.list` | GET | `/api/aclp/server` |
| `aclp.server.set` | PATCH | `/api/aclp/server/{name}` |
| `aclp.server.test` | POST | `/api/aclp/server/{name}/test` |
| `aclp.server.add` | POST | `/api/aclp/server` |
| `aclp.server.remove` | DELETE | `/api/aclp/server/{name}` |
| `mcp.list` | GET | `/api/mcp` |
| `mcp.server.get` | GET | `/api/mcp/server/{name}` |
| `mcp.server.set` | POST | `/api/mcp/server/{name}` |
| `mcp.server.remove` | DELETE | `/api/mcp/server/{name}` |
| `mcp.server.login` | POST | `/api/mcp/server/{name}/connect` |
| `mcp.server.logout` | POST | `/api/mcp/server/{name}/logout` |
| `mcp.import.list` | GET | `/api/mcp/import` |
| `mcp.import.run` | POST | `/api/mcp/import` |
| `stem.list` | GET | `/api/stem` |
| `stem.set` | POST | `/api/stem/{name}` |
| `stem.remove` | DELETE | `/api/stem/{name}` |
| `stem.run` | POST | `/api/stem/{name}/run` |
| `stem.run.list` | GET | `/api/stem/{name}/run` |
| `experimental.mcp.connect` | POST | `/api/experimental/mcp/{server}/connect` |
| `experimental.mcp.disconnect` | POST | `/api/experimental/mcp/{server}/disconnect` |
| `session.command` | POST | `/api/session/{sessionID}/command` |
| `command.list` | GET | `/api/command` |
| `skill.list` | GET | `/api/skill` |
| `skill.settings.get` | GET | `/api/skill/settings` |
| `skill.settings.set` | POST | `/api/skill/settings` |
| `compaction.settings.set` | POST | `/api/compaction/settings` |

Kept: 92 of 99 operations.

`command.list` carries one entry per name a user can run, aliases included. `skill.list` entries add `args` (the argument hint), `plugin`, `userInvocable` and the `plugin` scope.

`session.message.list` accepts `limit` (1 to 1000, default 100; 0 is a 400, larger values are clamped), `order`, and `cursor`. Omit `cursor` on
the first request. To continue, pass the opaque `cursor.next` value unchanged as
the `cursor` query parameter and keep the same `order` as on the first request.
Stop when `cursor.next` is `null`.

Context breakdown is a read-only estimate of the next request's shared system/tool
prefix and projected history, including compaction and cleared or deduplicated
outputs. It always returns `estimated: true`, with `limit.context` set to the model
catalog limit (0 when unknown). Categories are `instructions`, `tool_definitions`,
`conversation`, `files`, `tool_results`, and `reasoning`. Each category includes
`items: [{label, tokens}]`; item sums equal category tokens and category sums equal
`total`. Successful read outputs and attached file text count only as files.
Reasoning text counts only when retained by the configured provider; opaque
signatures, cache usage counters and transport framing are not token estimates.
Inspection does not compact, run tools, authenticate or make provider requests;
context injected by request hooks is excluded. The Context tab shows an opening-time
snapshot: `r` refreshes it, up/down selects a category, and Page Up/Page Down scrolls
its item details.

Task usage retains cumulative cost and tokens. `lastStepSeq` is the latest
finished assistant step’s position in the child session’s event log, and
`lastStepTokens` is that step’s provider-reported usage, or null if unreported.
The Agents panel shows that step’s input (including cached input once), with
`-` for unreported usage and `0` for a reported zero, and the output of every
step so far. It follows each child step as it ends: the cumulative output of
the last task read plus the steps the event stream reported after `lastStepSeq`.

`workflow.save` saves a run's journaled script under a reusable name in the
project's `.plasma/workflows/` or the server user's `~/.plasma/workflows/`. It
returns the saved definition without overwriting existing files. A run
launched by the `workflow` tool saves like any other. The TUI refreshes
discovery after saving. `workflow.start` accepts optional JSON `args`; when
present, even `null`, it supplies the script's `args` instead of the legacy
string `input`.

MCP imports support Codex, opencode and Endurance.

`session.shell` takes exactly one of `command` or `backgroundCommand`. Both use the session queue. `backgroundCommand` starts directly as a shell task with its own log and cancellation; older servers reject it rather than falling back to foreground execution.

## Deferred HTTP operations

| Operation | Method | Path |
| --- | --- | --- |
| `session.fork` | POST | `/api/session/{sessionID}/fork` |
| `session.generate` | POST | `/api/session/{sessionID}/generate` |
| `session.revert.stage` | POST | `/api/session/{sessionID}/revert/stage` |
| `session.revert.clear` | DELETE | `/api/session/{sessionID}/revert` |
| `experimental.session.export` | GET | `/api/experimental/session/{sessionID}/export` |
| `integration.command.connect` | POST | `/api/integration/{integrationID}/connect/command` |
| `integration.command.status` | GET | `/api/integration/{integrationID}/connect/command/{attemptID}` |

Deferred: 7 of 99 operations.

## Kept events

| Event | Surface |
| --- | --- |
| `form.cancelled` | SSE live or durable; a question dismissed or expired |
| `form.created` | SSE live or durable; a question asked, its `metadata` naming whether the asker waits (`blocking`) |
| `form.replied` | SSE live or durable; a question answered |
| `permission.asked` | SSE live or durable |
| `permission.replied` | SSE live or durable |
| `model.selected` | Durable notification to reload the remembered selection for new sessions |
| `server.connected` | SSE live or durable |
| `server.resources` | Live only; `data.low` lists `{kind, text}` for each low resource, empty once all recovered; sent after `server.connected` while any is low |
| `session.execution.failed` | SSE live or durable |
| `session.execution.interrupted` | SSE live or durable |
| `session.execution.started` | SSE live or durable |
| `session.execution.succeeded` | SSE live or durable; `turnID` identifies the finished turn |
| `session.hook.decided` | SSE live or durable |
| `session.hook.skipped` | SSE live or durable |
| `session.idle` | SSE live or durable |
| `session.input.updated` | Durable receipt; same shape as `session.input.get` data |
| `session.inbox.cancelled` | SSE live or durable |
| `session.inbox.delivered` | SSE live or durable |
| `session.inbox.enqueued` | SSE live or durable |
| `session.mcp.failed` | SSE live or durable |
| `session.prompt.suggested` | Live only, opt-in; `sessionID`, `turnID`, `text` |
| `session.reasoning.delta` | SSE live or durable |
| `session.reasoning.ended` | SSE live or durable |
| `session.reasoning.started` | SSE live or durable |
| `session.status` | SSE live or durable |
| `session.step.ended` | SSE live or durable |
| `session.step.failed` | SSE live or durable |
| `session.step.started` | SSE live or durable |
| `session.model.updated` | Reload effective model and effort in the affected session |
| `session.step.streamed` | SSE live or durable |
| `session.text.delta` | SSE live or durable |
| `session.text.ended` | SSE live or durable |
| `session.text.started` | SSE live or durable |
| `session.tool.called` | SSE live or durable |
| `session.tool.failed` | SSE live or durable |
| `session.tool.input.ended` | SSE live or durable |
| `session.tool.input.started` | SSE live or durable |
| `session.tool.progress` | SSE live or durable |
| `session.tool.success` | SSE live or durable |
| `session.updated` | SSE live or durable |
| `skill.canceled` | Durable skill load status |
| `skill.failed` | Durable skill load status |
| `skill.loaded` | Durable skill load status |
| `skill.loading` | Durable skill load status |
| `task.updated` | SSE live or durable |
| `workflow.run.updated` | SSE live or durable |
| `workflow.step.updated` | SSE live or durable |

For `session.reasoning.started`, `session.reasoning.delta`, and
`session.reasoning.ended`, `data.ordinal` is the zero-based position of the
visible, nonempty reasoning block within an assistant attempt. For blocks
finalized once, ordinals are dense and all events for a block share its
ordinal. Blocks that have never contained visible text emit no reasoning
events and consume no ordinal. When a retry starts a new attempt, ordinals
restart at zero.

Legacy part updates reserve the ordinal of their first visible text. An
explicit empty-text update to a previously visible part emits
`session.reasoning.ended` with empty text at that same ordinal. This clears
the text for a client that receives the update; omission from history alone
does not signal removal. Reserved slots can leave gaps in SSE ordinals.
History lists visible reasoning text in stored order. A reasoning part
carries `ordinal` when its SSE ordinal differs from its zero-based position
among visible reasoning parts. A part that was once visible and is now hidden
is listed with empty `text`, its `ordinal` and `hidden: true`, so a client
that missed the clear removes that slot. Hidden parts never seen are omitted. Provider signatures and redacted payloads
are not public.

Kept: 47 events. There are no deferred events: every event the TUI reducer
handles belongs to the conversation loop or orchestration. The skill lifecycle
events (`skill.loading`, `skill.loaded`, `skill.failed`, `skill.canceled`)
update the [skill status line](tui-interfaces.md#skill-invocations).

`session.tool.progress` carries the running tool's output so far (the last 64 KiB)
and replaces the previous one; the server sends it at most every 100 ms per call
and always sends the latest output before it goes quiet.

Failure events `session.step.failed` and `session.execution.failed` may include
`cause` (`type`: `provider` or `execution`, `message`, `retryable`, optional HTTP
`status`) and `recoverable`, which equals `cause.retryable`. Provider messages
are bounded safe summaries, not response bodies, URLs or authentication details.
The existing step `error` object and execution `error` string are unchanged.
Older stored failures may omit the new fields; interruptions do not gain them.

`session.prompt` selects input intent with `delivery`: `steer` (the default)
joins the current turn or starts one; `queue` waits for the next turn. The
`resume` field does not select delivery.

`session.input.get` returns `{ "data": receipt }`, or `{ "data": null }` for
an unknown request. The receipt has `sessionID`, `requestID`, `revision: 1`,
`intent` (`steer` or `queue`) and `state` (`admitted`, `delivered`, `consumed`,
`cancelled` or `rejected`). Optional `admission` records `started`, `steering`
or `queued`; it is not proof of delivery. `actualDelivery` (`steer` or
`nextTurn`), `messageID` and `turnID` come from actual input delivery.
`firstStepID` is the assistant message ID of the first logical provider step
that consumes the input, after policy checks at the dispatch boundary; it is
not proof the remote provider received a request. Rejection may include a
sanitized `reason` with `type` and `message`. A rejected input is kept for the
client's draft recovery but is excluded from model input, so retrying it sends
it once; an interrupt, failure or denial that ends a turn before dispatch
rejects its undispatched inputs this way, except a synthetic input, which only
the model reads and so stays in model input. A restart does not reject an
undispatched input: its top-level session runs again, however many restarts
come first (once, by the resuming task when a task resumes it), the rerun
consumes it, and `turnID` then names the rerun. A child session nothing resumes
rejects it. A `delivered` receipt in an idle session whose last turn no restart
ended is left as it is. Unknown historical turn/step
facts stay absent. `session.input.updated` carries the same receipt directly,
projected at that event's durable cursor so replay cannot expose later state.

For `session.prompt` and `session.input.get`, HTTP errors use
`application/json` with a single string field: `{ "message": "..." }`. Use
the HTTP status to classify the error; the message is not a typed error code.
Both operations return `401` for missing or wrong credentials, `400` for an
unreadable or malformed JSON body, `404` for an unknown session, `413` for a
body over 16 MiB, `500` for internal failures, or `503` if the kernel has
stopped. `session.prompt` also uses `400` for invalid prompt input or model
selection, `404` if the original prompt cannot be found during a duplicate
retry, and `409` for a full input queue or a prompt ID already owned by another
session. An unknown request ID in an existing session is not an HTTP error:
`session.input.get` returns `200` with `{ "data": null }`.

## Deferred events

None. A deferred surface emits no events because its emitters are deleted with it.

## Local incident capture

`plasma incident <session-id|last> --output <new-file>` writes a private, bounded metadata snapshot on Unix. It reads the local store, a recent matching TUI metadata sample when available, and logs, not HTTP or SSE. See [CLI](cli.md) for the fields it reports and what it cannot observe.

## Kept TUI commands

| Command | Scope |
| --- | --- |
| `help` | client |
| `delivery` | client |
| `pending` | client |
| `recover-draft` | client |
| `exit` | client |
| `settings` | client |
| `theme` | client |
| `mode` | client |
| `search` | client |
| `return` | client |
| `quiet` | client |
| `copy` | client |
| `copy-command` | client |
| `new` | client |
| `home` | client |
| `sessions` | client |
| `rename` | client |
| `cd` | client |
| `tasks` | client |
| `questions` | client |
| `goal` | client |
| `diff` | client |
| `retry` | client |
| `interrupt` | client |
| `models` | client |
| `effort` | client |
| `fast` | client |
| `connect` | client |
| `aclp` | client |
| `mcp` | client |
| `stem` | client |
| `inspect` | client |
| `workflows` | client |
| `approvals` | client |
| `compact` | client |
| `review` | server skill |
| `init` | server skill |
| `skills` | client |

Kept: 38 fixed commands.

`/<workflow-name> [input]` launches a discovered workflow for the active session
through the same script approval as `/workflows`. Extra text becomes the string
input. Built-in slash commands, server commands and skills keep precedence.

## Deferred TUI commands

| Command | Reason |
| --- | --- |
| `fork` | session surgery is deferred |
| `export` | session export is deferred |
| `btw` | side-question chat is deferred |
| `undo` | session revert is deferred |
| `redo` | session revert is deferred |

Deferred: 5 commands.

### Resuming sessions as subagents

Ask Plasma to resume named existing sessions here. Plasma previews the selected
session IDs before resuming a broad selection. The `session_resume` tool accepts
those IDs and a continuation prompt; without a prompt it just previews them.
An active turn is followed instead of prompted again. Each attachment keeps the
original session and directory and appears in the Agents tree and on the tool's
transcript entry. A purple spinner and the `resumed` label mark active work.
