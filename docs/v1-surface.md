# Internal surface test fixture

`crates/plasma-tui-core/tests/surface.rs` includes this file. The headings and
counts match the test parser; operation IDs are internal, not network routes.

## Kept HTTP operations

| ID |
| --- |
| `server.info` |
| `mermaid.render` |
| `config.get` |
| `location.get` |
| `vcs.get` |
| `location.reload` |
| `session.list` |
| `session.create` |
| `session.active` |
| `session.get` |
| `session.contextBreakdown` |
| `session.tools` |
| `session.message.list` |
| `session.prompt` |
| `session.input.get` |
| `session.shell` |
| `session.switchModel` |
| `session.interrupt` |
| `session.background` |
| `session.permission.list` |
| `session.permission.reply` |
| `session.form.list` |
| `session.form.reply` |
| `session.form.cancel` |
| `question.list` |
| `question.reply` |
| `question.cancel` |
| `permission.request.list` |
| `reference.list` |
| `model.list` |
| `model.selection.get` |
| `model.selection.set` |
| `agent.list` |
| `task.list` |
| `task.get` |
| `task.cancel` |
| `task.restart` |
| `vcs.status` |
| `fs.find` |
| `event.subscribe` |
| `session.update` |
| `session.synthetic` |
| `session.move` |
| `session.retry` |
| `session.inbox.cancel` |
| `experimental.session.wait` |
| `session.diff` |
| `session.compact` |
| `provider.list` |
| `provider.get` |
| `provider.create` |
| `provider.update` |
| `provider.delete` |
| `integration.list` |
| `integration.connect.key` |
| `integration.custom.connect` |
| `integration.oauth.connect` |
| `integration.oauth.status` |
| `integration.oauth.complete` |
| `aclp.server.list` |
| `aclp.server.set` |
| `aclp.server.test` |
| `aclp.server.add` |
| `aclp.server.remove` |
| `mcp.list` |
| `mcp.server.get` |
| `mcp.server.set` |
| `mcp.server.remove` |
| `mcp.server.login` |
| `mcp.server.logout` |
| `mcp.import.list` |
| `mcp.import.run` |
| `experimental.mcp.connect` |
| `experimental.mcp.disconnect` |
| `session.command` |
| `command.list` |
| `skill.list` |
| `skill.settings.get` |
| `skill.settings.set` |
| `compaction.settings.set` |

Kept: 80 of 87 operations.

## Deferred HTTP operations

| ID |
| --- |
| `session.fork` |
| `session.generate` |
| `session.revert.stage` |
| `session.revert.clear` |
| `experimental.session.export` |
| `integration.command.connect` |
| `integration.command.status` |

Deferred: 7 of 87 operations.

## Kept events

| ID |
| --- |
| `form.cancelled` |
| `form.created` |
| `form.replied` |
| `permission.asked` |
| `permission.replied` |
| `model.selected` |
| `server.connected` |
| `server.resources` |
| `session.execution.failed` |
| `session.execution.interrupted` |
| `session.execution.started` |
| `session.execution.succeeded` |
| `session.hook.decided` |
| `session.hook.skipped` |
| `session.idle` |
| `session.input.updated` |
| `session.inbox.cancelled` |
| `session.inbox.delivered` |
| `session.inbox.enqueued` |
| `session.mcp.failed` |
| `session.prompt.suggested` |
| `session.reasoning.delta` |
| `session.reasoning.ended` |
| `session.reasoning.started` |
| `session.status` |
| `session.step.ended` |
| `session.step.failed` |
| `session.step.started` |
| `session.model.updated` |
| `session.step.streamed` |
| `session.text.delta` |
| `session.text.ended` |
| `session.text.started` |
| `session.tool.called` |
| `session.tool.failed` |
| `session.tool.input.ended` |
| `session.tool.input.started` |
| `session.tool.progress` |
| `session.tool.success` |
| `session.updated` |
| `skill.canceled` |
| `skill.failed` |
| `skill.loaded` |
| `skill.loading` |
| `task.updated` |

Kept: 45 events.

## Deferred events

## Kept TUI commands

| ID |
| --- |
| `help` |
| `delivery` |
| `pending` |
| `recover-draft` |
| `exit` |
| `settings` |
| `theme` |
| `mode` |
| `search` |
| `return` |
| `quiet` |
| `copy` |
| `copy-command` |
| `new` |
| `home` |
| `sessions` |
| `rename` |
| `cd` |
| `tasks` |
| `questions` |
| `goal` |
| `diff` |
| `retry` |
| `interrupt` |
| `models` |
| `effort` |
| `fast` |
| `connect` |
| `aclp` |
| `mcp` |
| `inspect` |
| `compact` |
| `review` |
| `init` |
| `skills` |

Kept: 35 fixed commands.

## Deferred TUI commands

| ID |
| --- |
| `fork` |
| `export` |
| `btw` |
| `undo` |
| `redo` |

Deferred: 5 commands.
