export * as GoalPlugin from "./goal.js"

import type { Context } from "@supercode/plugin/effect/plugin"
import { SessionEvent } from "@supercode/schema/session-event"
import { COMPLETE, fromMetadata, markOf, type Info } from "@supercode/schema/session-goal"
import { Effect, Stream } from "effect"
import { Bus } from "../bus.js"
import { Config } from "../config.js"
import { Session } from "../session.js"
import type { MessageDecodeError } from "../session/error.js"
import type { SessionMessage } from "../session/message.js"
import type { SessionSchema } from "../session/schema.js"

/** Automatic continuations allowed since the user last prompted, set, or resumed the goal. */
export const MAX_CONTINUATIONS = 20
const PAGE = 50

export const CONTINUE = `Continue working toward the session goal. If it is achieved and verified, say so and end your reply with a line containing only ${COMPLETE}.`

/**
 * With `goal.auto_continue`, continues an active session goal after a successful execution, a bounded number of times. It stops when the
 * agent's latest reply claims completion (the user then confirms with /goal done) and pauses the goal when the
 * allowance runs out or when execution is interrupted by the user or fails, so nothing re-arms it until the user
 * resumes it. The count is read from durable history, so a restart cannot reset it.
 */
export const Plugin = {
  id: "supercode.goal",
  effect: Effect.fn("GoalPlugin")(function* (_ctx: Context) {
    const bus = yield* Bus.Service
    const sessions = yield* Session.Service
    const config = yield* Config.Service

    const pause = (session: SessionSchema.Info, goal: Info) =>
      sessions.setMetadata({
        sessionID: session.id,
        metadata: { ...session.metadata, goal: { ...goal, status: "paused" } },
      })

    // Newest first, back to the latest user prompt or goal start.
    const progress = (
      sessionID: SessionSchema.ID,
      cursor?: SessionMessage.ID,
      found: { readonly continued: number; readonly claimed?: boolean } = { continued: 0 },
    ): Effect.Effect<{ readonly continued: number; readonly claimed: boolean }, MessageDecodeError> =>
      Effect.gen(function* () {
        const page = yield* sessions
          .messages({
            sessionID,
            order: "desc",
            limit: PAGE,
            cursor: cursor === undefined ? undefined : { id: cursor, direction: "next" },
          })
          .pipe(Effect.catchTag("Session.NotFoundError", () => Effect.succeed([])))
        const boundary = page.findIndex(
          (message) =>
            message.type === "user" || (message.type === "synthetic" && markOf(message.metadata) === "start"),
        )
        const scanned = boundary === -1 ? page : page.slice(0, boundary)
        const next = {
          continued:
            found.continued +
            scanned.filter((message) => message.type === "synthetic" && markOf(message.metadata) === "continue").length,
          claimed: found.claimed ?? claimsCompletion(scanned.find((message) => message.type === "assistant")),
        }
        const last = page.at(-1)
        if (boundary !== -1 || page.length < PAGE || next.continued >= MAX_CONTINUATIONS || !last)
          return { continued: next.continued, claimed: next.claimed ?? false }
        return yield* progress(sessionID, last.id, next)
      })

    // Annotated because Session.synthetic's type is inferred through the instance graph that lists this plugin.
    const settled = Effect.fn("GoalPlugin.settled")(function* (
      event: SessionEvent.Execution.Succeeded | SessionEvent.Execution.Interrupted | SessionEvent.Execution.Failed,
    ): Effect.fn.Return<void, unknown> {
      const session = yield* sessions.get(event.data.sessionID)
      const goal = fromMetadata(session.metadata)
      if (session.parentID || goal?.status !== "active") return
      if (event.type === "session.execution.failed") return yield* pause(session, goal)
      if (event.type === "session.execution.interrupted") {
        // Shutdown keeps the run for restart recovery; only a deliberate stop pauses the goal.
        if (event.data.reason === "user" || event.data.reason === "inactivity") yield* pause(session, goal)
        return
      }
      if (Config.latest(yield* config.entries(), "goal")?.auto_continue !== true) return
      const found = yield* progress(session.id)
      if (found.claimed) return
      if (found.continued >= MAX_CONTINUATIONS) return yield* pause(session, goal)
      yield* sessions.synthetic({
        sessionID: session.id,
        text: CONTINUE,
        description: `Goal: continuing (${found.continued + 1}/${MAX_CONTINUATIONS})`,
        metadata: { goal: "continue" },
        delivery: "queue",
      })
    })

    yield* bus
      .subscribe([SessionEvent.Execution.Succeeded, SessionEvent.Execution.Interrupted, SessionEvent.Execution.Failed])
      .pipe(
        Stream.runForEach((event) =>
          settled(event).pipe(
            Effect.catchCause((cause) =>
              Effect.logError("session goal continuation failed", { sessionID: event.data.sessionID, cause }),
            ),
          ),
        ),
        Effect.forkScoped({ startImmediately: true }),
      )
  }),
}

function claimsCompletion(message: SessionMessage.Info | undefined) {
  if (message?.type !== "assistant") return undefined
  return message.content.some(
    (part) =>
      part.type === "text" && part.text.split("\n").some((line) => line.replace(/[*_`]/g, "").trim() === COMPLETE),
  )
}
