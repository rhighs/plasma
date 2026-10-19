import { SessionGoal } from "@supercode/schema/session-goal"
import type { BuiltinSkill } from "../../skills/model/skills"

export const GOAL_COMMAND: BuiltinSkill = {
  kind: "builtin",
  name: "goal",
  invocation: "goal",
  description: "Set, check or clear the session goal.",
  scope: "builtin",
  source: "supercode",
}

export function parseGoalCommand(text: string): SessionGoal.Command | undefined {
  const match = /^\s*\/goal(?:\s+([\s\S]*))?$/i.exec(text)
  if (!match) return undefined
  return SessionGoal.command(match[1] ?? "")
}

export function goalStartPrompt(text: string): string {
  return `Work toward the session goal: ${text}`
}
