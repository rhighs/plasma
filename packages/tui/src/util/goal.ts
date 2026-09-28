import type { SessionMetadata } from "@supercode/client"
import { SessionGoal } from "@supercode/schema/session-goal"

export const GOAL_USAGE = "Usage: /goal [set <text> | accept <criterion> | pause | resume | done | clear]"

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

/** Parses `/goal` arguments against the current goal. */
export function goalChange(input: string | undefined, current: SessionGoal.Info | undefined): GoalChange {
  const text = input?.trim() ?? ""
  if (!text) return { type: "show" }
  const command = text.split(/\s+/, 1)[0].toLowerCase()
  const argument = text.slice(command.length).trim()
  if (command === "set") {
    if (!argument) return { type: "error", message: GOAL_USAGE }
    return {
      type: "update",
      goal: { text: argument, status: "active" },
      start: { text: "The user set the session goal. Start working toward it.", description: `Goal set: ${argument}` },
      message: "Goal set",
    }
  }
  if (!current) return { type: "error", message: "No goal is set. Use /goal set <text>." }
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
  if (command === "clear") return { type: "update", goal: undefined, message: "Goal cleared" }
  return { type: "error", message: GOAL_USAGE }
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
