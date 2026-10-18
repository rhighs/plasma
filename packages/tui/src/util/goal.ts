import type { SessionMessageInfo, SessionMetadata } from "@supercode/client"
import { SessionGoal } from "@supercode/schema/session-goal"

/** Setting a goal also asks the agent to begin work toward it. */
export function goalSet(text: string) {
  return {
    goal: { text, status: "active" as const },
    start: { text: "The user set the session goal. Start working toward it.", description: `Goal set: ${text}` },
  }
}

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

/** Session metadata with the goal replaced, or removed when `goal` is undefined; other keys are kept. */
export function goalMetadata(metadata: SessionMetadata | undefined, goal: SessionGoal.Info | undefined) {
  const rest: SessionMetadata = Object.fromEntries(
    Object.entries(metadata ?? {}).filter(([name]) => name !== SessionGoal.key),
  )
  if (!goal) return rest
  return {
    ...rest,
    [SessionGoal.key]: {
      text: goal.text,
      status: goal.status,
      ...(goal.acceptance ? { acceptance: [...goal.acceptance] } : {}),
      ...(goal.evidence ? { evidence: { ...goal.evidence } } : {}),
    },
  }
}
