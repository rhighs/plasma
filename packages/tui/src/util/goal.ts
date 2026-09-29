import type { SessionMessageInfo, SessionMetadata } from "@supercode/client"
import { SessionGoal } from "@supercode/schema/session-goal"
import { clock } from "../component/progress/format"

export const GOAL_USAGE = "Usage: /goal [<text> | status | accept <criterion> | pause | resume | done | clear]"
const NO_GOAL = "No goal is set. Use /goal <text>."

/** Verbs that clear an active goal. */
const CLEAR = new Set(["clear", "stop", "off", "reset", "none", "cancel"])
/** Verbs that show the goal without changing it. */
const STATUS = new Set(["status", "show"])
/** Verbs that need an existing goal. */
const EXISTING = new Set(["accept", "pause", "resume", "done", "complete"])

export type GoalChange =
  | { readonly type: "show" }
  | { readonly type: "error"; readonly message: string }
  | {
      readonly type: "update"
      readonly goal: SessionGoal.Info | undefined
      /** Starting or resuming a goal also asks the agent to begin work toward it. */
      readonly start?: { readonly text: string; readonly description: string }
      readonly message: string
    }

/** Setting a goal also asks the agent to begin work toward it. */
export function goalSet(text: string): GoalChange {
  return {
    type: "update",
    goal: { text, status: "active" },
    start: { text: "The user set the session goal. Start working toward it.", description: `Goal set: ${text}` },
    message: "Goal set",
  }
}

/**
 * Parses `/goal` arguments against the current goal. Bare text sets the goal, the way `/goal <condition>` works in
 * other agents; `set` stays as an explicit alias.
 */
export function goalChange(input: string | undefined, current: SessionGoal.Info | undefined): GoalChange {
  const text = input?.trim() ?? ""
  if (!text) return { type: "show" }
  const command = text.split(/\s+/, 1)[0]!.toLowerCase()
  const argument = text.slice(command.length).trim()
  if (STATUS.has(command)) return current ? { type: "show" } : { type: "error", message: NO_GOAL }
  if (command === "set") return argument ? goalSet(argument) : { type: "error", message: GOAL_USAGE }
  if (CLEAR.has(command))
    return current ? { type: "update", goal: undefined, message: "Goal cleared" } : { type: "error", message: NO_GOAL }
  if (!current) {
    if (EXISTING.has(command)) return { type: "error", message: NO_GOAL }
    return goalSet(text)
  }
  if (command === "accept") {
    if (!argument) return { type: "error", message: GOAL_USAGE }
    return {
      type: "update",
      goal: { ...current, acceptance: [...(current.acceptance ?? []), argument] },
      message: "Acceptance criterion added",
    }
  }
  if (command === "pause") {
    if (current.status !== "active") return { type: "error", message: `The goal is already ${current.status}.` }
    return { type: "update", goal: { ...current, status: "paused" }, message: "Goal paused" }
  }
  if (command === "resume") {
    if (current.status === "active") return { type: "error", message: "The goal is already active." }
    return {
      type: "update",
      goal: { ...current, status: "active" },
      start: { text: "The user resumed the session goal. Continue working toward it.", description: "Goal resumed" },
      message: "Goal resumed",
    }
  }
  if (command === "done" || command === "complete") {
    if (current.status === "completed") return { type: "error", message: "The goal is already completed." }
    return { type: "update", goal: { ...current, status: "completed" }, message: "Goal completed" }
  }
  return goalSet(text)
}

/**
 * Running time and automatic continuations of the goal, read back from the transcript: the goal started at the last
 * user prompt or synthetic goal start, and every synthetic continuation after it is one evaluated turn.
 */
export function goalRun(messages: readonly SessionMessageInfo[]): { readonly startedAt?: number; readonly turns: number } {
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

/** One line describing a goal's state, shown in the status dialog and beside the prompt. */
export function goalHeadline(
  goal: SessionGoal.Info,
  run: { readonly startedAt?: number; readonly turns: number },
  options: { readonly now: number; readonly cost?: number },
) {
  return [
    goal.status,
    goal.status === "active" && run.startedAt !== undefined ? `running ${clock(options.now - run.startedAt)}` : "",
    run.turns ? `${run.turns} ${run.turns === 1 ? "turn" : "turns"}` : "",
    options.cost ? `$${options.cost.toFixed(2)}` : "",
  ]
    .filter(Boolean)
    .join(" · ")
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
