import type { SessionMessageInfo } from "@supercode/client"
import { SessionGoal } from "@supercode/schema/session-goal"

/**
 * Running time and automatic continuations of the goal, read back from the transcript: the goal started at the last
 * user prompt or synthetic goal start, and every synthetic continuation after it is one evaluated turn.
 */
export function goalRun(messages: readonly SessionMessageInfo[]): {
  readonly startedAt?: number
  readonly turns: number
} {
  let turns = 0
  for (let index = messages.length - 1; index >= 0; index--) {
    const message = messages[index]!
    if (message.type === "user") return { startedAt: message.time.created, turns }
    if (message.type !== "synthetic") continue
    const mark = SessionGoal.markOf(message.metadata)
    if (mark === "start") return { startedAt: message.time.created, turns }
    if (mark === "continue") turns++
  }
  return { turns }
}
