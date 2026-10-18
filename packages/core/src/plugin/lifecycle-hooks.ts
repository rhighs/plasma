export * as LifecycleHooksPlugin from "./lifecycle-hooks.js"

import type { Context } from "@supercode/plugin/effect/plugin"
import { Tool } from "@supercode/schema/tool"
import { AppProcess } from "@supercode/util/process"
import { Effect, Stream } from "effect"
import { Bus } from "../bus.js"
import { Config } from "../config.js"
import { LifecycleHooks } from "../lifecycle-hooks.js"
import { Location } from "../location.js"
import { Session } from "../session.js"
import { SessionEvent } from "../session/event.js"
import type { SessionSchema } from "../session/schema.js"

/** Most consecutive times an AgentIdle hook may send a Session back to work before the user prompts again. */
export const MAX_IDLE_REENTRY = 3

const feedback = (event: string, context: readonly string[]) =>
  context.length ? `<hook event="${event}">\n${context.join("\n")}\n</hook>` : undefined

/**
 * Runs configured `hooks` around tools, model requests, compaction and idle Sessions. Handlers observe by default;
 * BeforeTool may block a call, AfterTool and ToolFailed may add feedback for the model, and AgentIdle may send the
 * Session back to work with the handler's reason, a bounded number of times.
 */
export const Plugin = {
  id: "supercode.lifecycle-hooks",
  effect: Effect.fn("LifecycleHooksPlugin")(function* (ctx: Context) {
    const config = yield* Config.Service
    const processes = yield* AppProcess.Service
    const location = yield* Location.Service
    const bus = yield* Bus.Service
    const sessions = yield* Session.Service
    const reentries = new Map<SessionSchema.ID, number>()

    const run = (input: Omit<LifecycleHooks.RunInput, "directory">): Effect.Effect<LifecycleHooks.Outcome> =>
      LifecycleHooks.run({ ...input, directory: location.directory }).pipe(
        Effect.provideService(Config.Service, config),
        Effect.provideService(AppProcess.Service, processes),
        Effect.catch((cause) =>
          Effect.logWarning("lifecycle hook failed", { event: input.event, cause }).pipe(
            Effect.as(LifecycleHooks.none),
          ),
        ),
      )

    yield* ctx.tool.hook(
      "execute.before",
      (event): Effect.Effect<void, Tool.Error> =>
        Effect.gen(function* () {
          const outcome = yield* run({
            event: "BeforeTool",
            match: event.tool,
            sessionID: event.sessionID,
            payload: { tool: event.tool, input: event.input, agent: event.agent },
          })
          if (outcome.blocked)
            return yield* new Tool.Error({
              message: `Blocked by a BeforeTool hook: ${outcome.reason ?? "no reason given"}`,
            })
        }),
    )

    yield* ctx.tool.hook(
      "execute.after",
      (event): Effect.Effect<void> =>
        Effect.gen(function* () {
          const failed = event.status === "error"
          const outcome = yield* run({
            event: failed ? "ToolFailed" : "AfterTool",
            match: event.tool,
            sessionID: event.sessionID,
            payload: {
              tool: event.tool,
              input: event.input,
              agent: event.agent,
              ...(event.status === "error" ? { error: event.error.message } : { output: event.result.output }),
            },
          })
          const text = feedback(failed ? "ToolFailed" : "AfterTool", [
            ...outcome.context,
            ...(outcome.blocked && outcome.reason ? [outcome.reason] : []),
          ])
          if (!text) return
          if (event.status === "error") {
            event.error = new Tool.Error({
              message: `${event.error.message}\n\n${text}`,
              metadata: event.error.metadata,
            })
            return
          }
          const content = event.result.content
          const base =
            content === undefined
              ? [{ type: "text" as const, text: JSON.stringify(event.result.output ?? null) }]
              : typeof content === "string"
                ? [{ type: "text" as const, text: content }]
                : content
          event.result = { ...event.result, content: [...base, { type: "text", text }] }
        }),
    )

    yield* ctx.session.hook(
      "context",
      (event): Effect.Effect<void> =>
        Effect.gen(function* () {
          const outcome = yield* run({
            event: "BeforeModel",
            match: event.agent,
            sessionID: event.sessionID,
            payload: { agent: event.agent, model: event.model },
          })
          const text = feedback("BeforeModel", outcome.context)
          if (text) event.system.push({ type: "text", text })
        }),
    )

    yield* ctx.session.hook(
      "compaction",
      (event): Effect.Effect<void> =>
        Effect.gen(function* () {
          const outcome = yield* run({
            event: "BeforeCompact",
            match: event.agent,
            sessionID: event.sessionID,
            payload: { agent: event.agent, messages: event.messages.length },
          })
          const text = feedback("BeforeCompact", outcome.context)
          if (text) event.system.push({ type: "text", text })
        }),
    )

    const observe = (
      event:
        | typeof SessionEvent.Step.Ended.Type
        | typeof SessionEvent.Compaction.Ended.Type
        | typeof SessionEvent.Execution.Succeeded.Type
        | typeof SessionEvent.InboxEnqueued.Type,
    ): Effect.Effect<void> =>
      Effect.gen(function* () {
        const sessionID = event.data.sessionID
        if (event.type === SessionEvent.InboxEnqueued.type) {
          if (event.data.item.type === "user") reentries.delete(sessionID)
          return
        }
        if (event.type === SessionEvent.Step.Ended.type) {
          yield* run({ event: "AfterModel", sessionID, payload: { step: event.data } })
          return
        }
        if (event.type === SessionEvent.Compaction.Ended.type) {
          yield* run({ event: "AfterCompact", sessionID, payload: {} })
          return
        }
        const session = yield* sessions.get(sessionID)
        if (session.parentID) return
        const outcome = yield* run({ event: "AgentIdle", match: session.agent, sessionID, payload: {} })
        if (!outcome.blocked) return
        const count = (reentries.get(sessionID) ?? 0) + 1
        if (count > MAX_IDLE_REENTRY) {
          yield* Effect.logWarning("AgentIdle hook re-entry limit reached", { sessionID })
          return
        }
        reentries.set(sessionID, count)
        yield* sessions.synthetic({
          sessionID,
          text: ["An AgentIdle hook sent you back to work:", outcome.reason ?? "Continue.", ...outcome.context].join(
            "\n",
          ),
          description: `AgentIdle hook (${count}/${MAX_IDLE_REENTRY})`,
          metadata: { hook: "AgentIdle" },
          delivery: "queue",
        })
      }).pipe(Effect.catchCause((cause) => Effect.logWarning("lifecycle hook observer failed", { cause })))

    yield* bus
      .subscribe([
        SessionEvent.Step.Ended,
        SessionEvent.Compaction.Ended,
        SessionEvent.Execution.Succeeded,
        SessionEvent.InboxEnqueued,
      ])
      .pipe(Stream.runForEach(observe), Effect.forkScoped({ startImmediately: true }))
  }),
}
