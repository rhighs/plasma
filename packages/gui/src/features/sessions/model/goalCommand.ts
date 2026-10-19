import type { SessionMetadata } from "@supercode/client"
import type { BuiltinSkill } from "../../skills/model/skills"

export const GOAL_COMMAND: BuiltinSkill = {
  kind: "builtin",
  name: "goal",
  invocation: "goal",
  description: "Set, view, pause, resume, complete or clear the session goal.",
  scope: "builtin",
  source: "supercode",
}

export type GoalCommand =
  | { kind: "view" }
  | { kind: "set"; text: string }
  | { kind: "pause" | "resume" | "complete" | "clear" }

export type GoalStatus = "active" | "paused" | "completed"

export type Goal = {
  text: string
  status: GoalStatus
  acceptance?: string[]
  evidence?: Record<string, { status: "met" | "unmet"; evidence: string; source?: string; time: number }>
}

const WORDS = ["pause", "resume", "complete", "clear"] as const

export function parseGoalCommand(text: string): GoalCommand | undefined {
  const m = /^\s*\/goal(?:\s+([\s\S]*))?$/i.exec(text)
  if (!m) return undefined
  const arg = (m[1] ?? "").trim()
  if (!arg) return { kind: "view" }
  const word = WORDS.find((w) => w === arg.toLowerCase())
  if (word) return { kind: word }
  if (arg.toLowerCase() === "status") return { kind: "view" }
  return { kind: "set", text: arg }
}

export function readGoal(metadata: Readonly<Record<string, unknown>> | undefined): Goal | undefined {
  const val = metadata?.goal
  if (typeof val !== "object" || val === null) return undefined
  const goal = val as Partial<Goal>
  if (typeof goal.text !== "string") return undefined
  if (goal.status !== "active" && goal.status !== "paused" && goal.status !== "completed") return undefined
  return goal as Goal
}

export function withGoal(metadata: SessionMetadata, goal: Goal | undefined): SessionMetadata {
  const rest = Object.fromEntries(Object.entries(metadata).filter(([k]) => k !== "goal"))
  return goal ? { ...rest, goal: goal as SessionMetadata[string] } : rest
}

export function describeGoal(goal: Goal) {
  const lines = (goal.acceptance ?? []).map((c) => `- ${c}: ${goal.evidence?.[c]?.status ?? "no evidence yet"}`)
  return [`Goal [${goal.status}]: ${goal.text}`, ...lines].join("\n")
}

export type GoalChange = { goal: Goal | undefined; start?: string; message: string }

export function applyGoal(cur: Goal | undefined, cmd: GoalCommand): GoalChange {
  if (cmd.kind === "view") return { goal: cur, message: cur ? describeGoal(cur) : "No goal is set." }
  if (cmd.kind === "set")
    return {
      goal: { text: cmd.text, status: "active" },
      start: "The user set the session goal. Start working toward it.",
      message: "Goal set.",
    }
  if (!cur) throw new Error("The session has no goal. Use /goal <text> first.")
  if (cmd.kind === "clear") return { goal: undefined, message: "Goal cleared." }
  if (cmd.kind === "complete") {
    if (cur.status === "completed") throw new Error("The goal is already completed.")
    return { goal: { ...cur, status: "completed" }, message: "Goal completed." }
  }
  if (cmd.kind === "pause") {
    if (cur.status !== "active") throw new Error(`The goal is already ${cur.status}.`)
    return { goal: { ...cur, status: "paused" }, message: "Goal paused." }
  }
  if (cur.status === "active") throw new Error("The goal is already active.")
  return { goal: { ...cur, status: "active" }, message: "Goal resumed." }
}
