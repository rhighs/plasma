export * as GoalPlugin from "./goal.js"

import type { Context } from "@supercode/plugin/effect/plugin"
import { SessionEvent } from "@supercode/schema/session-event"
import { COMPLETE, fromMetadata, markOf, met, type Info } from "@supercode/schema/session-goal"
import { Effect, Stream } from "effect"
import { Bus } from "../bus.js"
import { Config } from "../config.js"
import { Session } from "../session.js"
import type { MessageDecodeError } from "../session/error.js"
import type { SessionMessage } from "../session/message.js"
import type { SessionSchema } from "../session/schema.js"
import { Task } from "../task.js"

/** Automatic continuations allowed since the user last prompted, set, or resumed the goal. */
export const MAX_CONTINUATIONS = 20
const PAGE = 50

export const CONTINUE = `Continue working toward the session goal. If it is achieved and verified, say so and end your reply with a line containing only ${COMPLETE}.`

/**
 * The continuation prompt. Acceptance criteria without met evidence become the reason the loop keeps going, the way
 * Claude Code hands the evaluator's reason to the next turn.
 */
export const continueText = (goal: Info) => {
  const pending = (goal.acceptance ?? []).filter((criterion) => goal.evidence?.[criterion]?.status !== "met")
  if (pending.length === 0) return CONTINUE
  return `Continue working toward the session goal. Acceptance criteria still without met evidence: ${pending.join("; ")}. If it is achieved and verified, say so and end your reply with a line containing only ${COMPLETE}.`
}

/**
 * While a goal is active the session keeps working toward it without the user prompting each step: after every
 * successful run the plugin queues the next turn, a bounded number of times. It stops when the agent's reply claims
 * completion (the user then confirms with /goal done), when every acceptance criterion has met evidence, or when
 * background work is still in flight — that work delivers its own next turn. It pauses the goal when the allowance
 * runs out or when the user interrupts or the run fails, so nothing re-arms it until the user resumes it. The count is
 * read from durable history, so a restart cannot reset it.
 */
export const Plugin = {
  id: "supercode.goal",
  effect: Effect.fn("GoalPlugin")(function* (_ctx: Context) {
    const bus = yield* Bus.Service
    const sessions = yield* Session.Service
    const config = yield* Config.Service
    const tasks = yield* Task.Service

    const pause = (session: SessionSchema.Info, goal: Info) =>
      sessions.setMetadata({
        sessionID: session.id,
        metadata: { ...session.metadata, goal: { ...goal, status: "paused" } },
      })

    const complete = (session: SessionSchema.Info, goal: Info) =>
      sessions.setMetadata({
        sessionID: session.id,
        metadata: { ...session.metadata, goal: { ...goal, status: "completed" } },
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
      const settings = Config.latest(yield* config.entries(), "goal")
      // Goals keep the session going by default; goal.auto_continue false hands the pacing back to the user.
      if (settings?.auto_continue === false) return
      const found = yield* progress(session.id)
      if (found.claimed) return
      if (met(goal)) {
        // Every criterion has evidence: the loop has nothing left to check, so it stops here. Auto-complete closes
        // the goal; otherwise the user confirms with /goal done.
        if (settings?.auto_complete === true) yield* complete(session, goal)
        return
      }
      // Running subagents, teammates and workflows deliver their own next turn; continuing now would overlap them.
      const unfinished = yield* tasks.list({ rootID: session.id, finished: false }).pipe(Effect.catch(() => Effect.succeed([])))
      if (unfinished.length > 0) return
      if (found.continued >= MAX_CONTINUATIONS) return yield* pause(session, goal)
      yield* sessions.synthetic({
        sessionID: session.id,
        text: continueText(goal),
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
