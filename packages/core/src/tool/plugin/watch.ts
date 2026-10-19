export * as WatchTool from "./watch.js"

import { ToolFailure } from "@supercode/ai"
import type { Context } from "@supercode/plugin/effect/plugin"
import { Effect, Schema } from "effect"
import { FileAccess } from "../../file-access.js"
import { Permission } from "../../permission.js"
import { NonNegativeInt } from "../../schema.js"
import { Session } from "../../session.js"
import { SessionSchema } from "../../session/schema.js"
import { Watch } from "../../watch.js"
import { WatchSchema } from "../../watch/schema.js"

export const name = "watch"

export const Input = Schema.Struct({
  action: Schema.Literals(["start", "list", "status", "stop"]),
  command: Schema.optionalKey(Schema.String).annotate({
    description: "start: the long-running command to watch.",
  }),
  pattern: Schema.optionalKey(Schema.String).annotate({
    description: "start: regular expression a line must match to be queued. Defaults to any line.",
  }),
  workdir: Schema.optionalKey(Schema.String).annotate({
    description: "start: working directory. Defaults to the session's directory.",
  }),
  idleTimeoutMs: Schema.optionalKey(NonNegativeInt).annotate({
    description:
      "start: pause the watcher after the session has been inactive this long. Defaults to 30 minutes; 0 disables.",
  }),
  maxRuntimeMs: Schema.optionalKey(NonNegativeInt).annotate({
    description: "start: stop the watcher after this long. Defaults to 4 hours; 0 disables.",
  }),
  maxInjections: Schema.optionalKey(NonNegativeInt).annotate({
    description: "start: stop the watcher after this many queued items. Defaults to 100; 0 disables.",
  }),
  workflow: Schema.optionalKey(Schema.String).annotate({
    description:
      "start: name of a workflow to start with each queued batch as its input. Off by default; skipped while the session already runs a workflow.",
  }),
  id: Schema.optionalKey(Schema.String).annotate({
    description: "status/stop: a watcher id from list.",
  }),
})

const Output = Schema.Struct({
  count: Schema.Number,
  id: Schema.optionalKey(Schema.String),
  state: Schema.optionalKey(Schema.String),
})

export const description = [
  "Watches a long-running command and queues its matching output into this session.",
  "A watcher never steers or interrupts. Matching lines are normalised and collapsed into one item per 10s window with per-signature counts, then queued to land at the next turn boundary. A lines-per-minute budget suppresses bursts; the raw output stays in the spool file named on each item.",
  "start: runs the command and watches it. pattern filters lines (default any line). workdir defaults to the session directory. idleTimeoutMs pauses injection after the session sits inactive that long (default 30m); maxRuntimeMs stops the watcher (default 4h); maxInjections stops it after that many queued items (default 100). workflow also starts the named workflow with each batch as input.",
  "list: this session's watchers with state, injections, and the last matching line. status: one watcher in detail. stop: stops a watcher and kills its command.",
  "Watchers are process-local and stop on explicit stop, session end, an unrecovered command crash, max runtime, or the injection budget.",
].join("\n")

const line = (info: Watch.Info) =>
  [
    `${info.id} [${info.state}]${info.reason ? ` ${info.reason}` : ""}`,
    `injections=${info.injections} matched=${info.matched}${info.suppressed > 0 ? ` suppressed=${info.suppressed}` : ""}${info.workflow ? ` workflow=${info.workflow} runs=${info.workflowRuns}` : ""}`,
    info.command,
    ...(info.lastLine ? [`last: ${info.lastLine}`] : []),
    ...(info.spool ? [`spool: ${info.spool}`] : []),
  ].join("\n  ")

export const Plugin = {
  id: "supercode.tool.watch",
  effect: Effect.fn("WatchTool.Plugin")(function* (ctx: Context) {
    const sessions = yield* Session.Service
    const watch = yield* Watch.Service
    const permission = yield* Permission.Service
    const access = yield* FileAccess.Service

    const failure = (error: unknown) =>
      error instanceof ToolFailure
        ? error
        : new ToolFailure({ message: error instanceof Error ? error.message : String(error), error })

    const owned = Effect.fnUntraced(function* (sessionID: SessionSchema.ID, id: string | undefined) {
      if (!id || !Schema.is(WatchSchema.ID)(id))
        return yield* new ToolFailure({ message: "A valid watcher id is required" })
      const info = yield* watch.get(id)
      if (info === undefined) return yield* new ToolFailure({ message: `Watcher not found: ${id}` })
      if (info.sessionID !== sessionID)
        return yield* new ToolFailure({ message: `Watcher ${id} belongs to another session` })
      return info
    })

    yield* ctx.tool
      .transform((editor) =>
        editor.add({
          name,
          options: { codemode: false, permission: name },
          description,
          input: Input,
          output: Output,
          execute: (input, context) =>
            Effect.gen(function* () {
              if (input.action === "list") {
                const watchers = yield* watch.list(context.sessionID)
                return {
                  output: { count: watchers.length },
                  content: watchers.length ? watchers.map(line).join("\n") : "No watchers are running.",
                }
              }
              if (input.action === "start") {
                if (!input.command) return yield* new ToolFailure({ message: "start requires a command" })
                yield* permission
                  .assert({
                    action: name,
                    resources: [input.command],
                    sessionID: context.sessionID,
                    agent: context.agent,
                    source: { type: "tool", messageID: context.messageID, id: context.id },
                  })
                  .pipe(Effect.mapError((error) => new ToolFailure({ message: "Watcher start denied", error })))
                if (input.workflow !== undefined) {
                  if ((yield* sessions.get(context.sessionID)).parentID)
                    return yield* new ToolFailure({ message: "Only a top-level session can start a workflow." })
                  yield* permission
                    .assert({
                      action: "workflow",
                      resources: [input.workflow],
                      sessionID: context.sessionID,
                      agent: context.agent,
                      source: { type: "tool", messageID: context.messageID, id: context.id },
                    })
                    .pipe(Effect.mapError((error) => new ToolFailure({ message: "Workflow start denied", error })))
                }
                const cwd = input.workdir
                  ? (yield* access.resolve({ path: input.workdir, kind: "directory" })).absolute
                  : undefined
                const info = yield* watch.start({
                  sessionID: context.sessionID,
                  command: input.command,
                  ...(cwd === undefined ? {} : { cwd }),
                  ...(input.pattern === undefined ? {} : { pattern: input.pattern }),
                  ...(input.idleTimeoutMs === undefined ? {} : { idleTimeoutMs: input.idleTimeoutMs }),
                  ...(input.maxRuntimeMs === undefined ? {} : { maxRuntimeMs: input.maxRuntimeMs }),
                  ...(input.maxInjections === undefined ? {} : { maxInjections: input.maxInjections }),
                  ...(input.workflow === undefined ? {} : { workflow: input.workflow }),
                })
                return {
                  output: { count: 1, id: info.id, state: info.state },
                  content: `Watching ${info.id} (state ${info.state}). Matching output arrives as queued items at turn boundaries; use list, status ${info.id}, or stop ${info.id}.`,
                  metadata: { watchID: info.id },
                }
              }
              const info = yield* owned(context.sessionID, input.id)
              if (input.action === "stop") {
                const stopped = yield* watch.stop(info.id)
                return {
                  output: { count: 1, id: info.id, state: stopped?.state },
                  content: `Stopped ${info.id}: ${info.command}`,
                  metadata: { watchID: info.id },
                }
              }
              return {
                output: { count: 1, id: info.id, state: info.state },
                content: line(info),
                metadata: { watchID: info.id },
              }
            }).pipe(
              Effect.catchTag(
                "Watch.InvalidPatternError",
                (error) => new ToolFailure({ message: error.message, error }),
              ),
              Effect.catchTag(
                "Session.NotFoundError",
                (error) => new ToolFailure({ message: `Session not found: ${error.sessionID}`, error }),
              ),
              Effect.mapError(failure),
            ),
        }),
      )
      .pipe(Effect.orDie)
  }),
}
