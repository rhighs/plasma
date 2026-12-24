# Agent Client Protocol (ACP)

Plasma ships a built-in foreground [Agent Client Protocol](https://agentclientprotocol.com/) server under `plasma acp`. It answers clients that ask for **version 1** or **version 2**. It speaks newline-delimited JSON-RPC 2.0 over `stdin`/`stdout` with the kernel running in-process, keeping all diagnostics and errors on `stderr`. Exiting or closing stdio stops active work cleanly.

## Usage

```sh
plasma acp [--dir <path>] [--model <provider>/<model>[#<effort>]]
```

- `--dir <path>`: load `.plasma` configuration layers from `<path>` instead of the current directory.
- `--model <provider>/<model>[#<effort>]`: override the default model (and optional reasoning effort) for new sessions.

## T3 Code configuration

In T3 Code, open **Settings → Providers → Add provider → Show more → Local ACP command**. Name the provider `Plasma`, set **Executable** to the absolute path printed by `command -v plasma` on the T3 server machine, and add `acp` as a single **Argument**. Select Plasma when starting a thread. No registry entry or wrapper is needed.

Tested with T3 Code v0.1.13. Plasma runs file and shell tools without asking T3 for approval; use an isolated workspace for untrusted tasks. See the [T3 Code provider guide](https://github.com/pingdotgg/t3code/blob/v0.1.13/docs/user/providers-acp.md).

## Zed configuration

Add Plasma as a custom ACP agent in Zed's `settings.json`:

```json
{
  "agent_servers": {
    "Plasma": {
      "type": "custom",
      "command": "plasma",
      "args": ["acp"]
    }
  }
}
```

Zed connects over ACP v1, so its ACP beta feature flag is not needed. Zed also sends the MCP servers from its own settings. Plasma does not start them; add the ones you need to Plasma's [MCP configuration](settings.md#mcp-servers).

## Version negotiation

Plasma answers `protocolVersion: 1` with v1 and `2` or higher with v2. It rejects anything lower with `-32022` (`Unsupported protocol version`) and `{ "requested": 0, "supported": [1, 2] }`.

## Protocol v1 support

Plasma advertises `loadSession`, image and embedded-context prompts, and `session/list`, `session/close` and `session/delete`.

- **Prompts:** `session/prompt` returns a `stopReason` when the turn ends, after all of the turn's updates. A failed turn returns a JSON-RPC error. A prompt sent while a turn runs joins that turn and is answered with it, or runs next. `session/cancel` answers the running prompt and every queued one with `cancelled`.
- **Loading:** `session/load` replays the saved history before it responds.
- **Tool calls:** the first report of a call is `tool_call` and later ones are `tool_call_update`. File edits are `path`/`oldText`/`newText` diffs, one per changed section.
- **Config and commands:** `model` and `thought_level` are set with `session/set_config_option`. Commands arrive in `available_commands_update` after `session/new` and `session/load`.
- **Notices and compaction** are sent only to clients that advertise `session.notices` and `session.compaction`.

Limits compared with v2:

- Shell output appears when the command finishes, not while it runs.
- Subagents run, but the client sees only their final result. Output of background shells is not sent, and a single tool call cannot be cancelled.
- v1 cannot replace text that was already streamed. After a retried model call or a client that reads too slowly, a message can show partial text followed by the full text.
- Client-supplied MCP servers are accepted but not started. `session/resume` is not supported; use `session/load`.

## Protocol v2 support

In accordance with ACP v2, JSON-RPC batch arrays and `null` request IDs are rejected with `-32600`.

### Capabilities advertised

- `session`: baseline session lifecycle (`session/new`, `session/list`, `session/resume`, `session/close`, `session/prompt`, `session/cancel`, `session/update`)
- `session.delete`: `session/delete`
- `session.prompt.embeddedContext`: `text`, `resource_link`, and embedded text `resource` blocks
- `session.prompt.image`: `image` blocks with base64 data and an `image/*` MIME type
- Plasma uses its configured MCP servers. It does not advertise session MCP support and rejects client-supplied servers on new or resumed sessions.
- `session/new` and `session/resume` reject nonempty `additionalDirectories`; only the session's `cwd` is supported as a workspace root

### Methods and updates

- **Non-blocking prompts:** `session/prompt` echoes `user_message` and returns `{ "messageId": ... }` once admitted (including idempotency-key deduplication across reconnects). Foreground progress streams via `state_update` (`running` -> `idle` with `stopReason`).
- **Streaming content:** model output streams as `agent_message_chunk`, reasoning as `agent_thought_chunk`, and context/cost accounting as `usage_update`. If the client reads too slowly and Plasma drops chunks, it catches up from the saved session, and the full `agent_message` or `agent_thought` replaces what was streamed.
- **Tool calls, diffs, and terminals:** file edits emit `tool_call_update` with ACP v2 `git_patch` diffs using native absolute paths (`tool_call/cancel` cancels running cancellable tool calls such as subagents); `shell` calls and background shell tasks emit agent-owned `terminal_update` and base64 `terminal_output_chunk` updates (`terminal/cancel` cancels running background shells).
- **Plans, compaction, subagents, commands, and config:** `todo` maps to `plan_update`/`plan_removed`, `/compact` maps to `compaction_update`, subagents report via `subagent_update`, user-invocable skills appear in `availableCommands`, and `model` / `thought_level` are configurable via `session/set_config_option`.
- **Session list:** `session/list` leaves out archived sessions, including every `plasma ask` session. `session/resume` still opens them by ID.
- **History replay:** `session/resume` with `replayFrom: { "type": "start" }` replays retained history followed by `replay_complete` and a current `state_update` before returning.
