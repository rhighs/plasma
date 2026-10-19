export * as SessionGoal from "./session-goal.js"

import { Option, Schema } from "effect"
import { optional } from "./schema.js"

export const Status = Schema.Literals(["active", "paused", "completed"])
export type Status = typeof Status.Type

export const CriterionStatus = Schema.Literals(["met", "unmet"])
export type CriterionStatus = typeof CriterionStatus.Type

/** What an agent or workflow found about one acceptance criterion. */
export const Evidence = Schema.Struct({
  status: CriterionStatus,
  evidence: Schema.String,
  source: Schema.String.pipe(optional),
  time: Schema.Finite,
}).annotate({ identifier: "SessionGoal.Evidence" })
export interface Evidence extends Schema.Schema.Type<typeof Evidence> {}

/**
 * A goal the user set for a Session, kept in Session metadata under `goal`. An active goal is part of the agent's
 * instructions. Agents and workflows record evidence against its acceptance criteria, keyed by criterion text.
 */
export const Info = Schema.Struct({
  text: Schema.String,
  status: Status,
  acceptance: Schema.Array(Schema.String).pipe(optional),
  evidence: Schema.Record(Schema.String, Evidence).pipe(optional),
}).annotate({ identifier: "SessionGoal.Info" })
export interface Info extends Schema.Schema.Type<typeof Info> {}

/** Each acceptance criterion with the latest evidence recorded against it. */
export const criteria = (goal: Info) =>
  (goal.acceptance ?? []).map((text) => ({ text, evidence: goal.evidence?.[text] }))

/** Whether every acceptance criterion has evidence that it is met. A goal without criteria is never met this way. */
export const met = (goal: Info) =>
  (goal.acceptance?.length ?? 0) > 0 && criteria(goal).every((criterion) => criterion.evidence?.status === "met")

export const key = "goal"

/** Marks the synthetic messages that start or continue work on a goal, under `metadata.goal`. */
export const Mark = Schema.Literals(["start", "continue"])
export type Mark = typeof Mark.Type

/** The completion claim that closes a goal when all its criteria have met evidence. */
export const COMPLETE = "GOAL COMPLETE"

const decode = Schema.decodeUnknownOption(Info)
const decodeMark = Schema.decodeUnknownOption(Mark)

export const fromMetadata = (metadata: Readonly<Record<string, unknown>> | undefined) =>
  Option.getOrUndefined(decode(metadata?.[key]))

export const markOf = (metadata: Readonly<Record<string, unknown>> | undefined) =>
  Option.getOrUndefined(decodeMark(metadata?.[key]))

export type Command =
  | { readonly type: "status" }
  | { readonly type: "clear" }
  | { readonly type: "set"; readonly text: string }

export const command = (input: string): Command => {
  const text = input.trim()
  const word = text.toLowerCase()
  if (word === "" || word === "status") return { type: "status" }
  if (word === "clear") return { type: "clear" }
  return { type: "set", text }
}

export const start = (text: string) => ({
  text: "The user set the session goal. Start working toward it.",
  description: `Goal set: ${text}`,
  metadata: { [key]: "start" as const },
})

export const withGoal = <T>(metadata: Readonly<Record<string, T>> | undefined, goal: Info | undefined) => {
  const rest = Object.fromEntries(Object.entries(metadata ?? {}).filter(([name]) => name !== key))
  if (!goal) return rest
  return {
    ...rest,
    [key]: {
      text: goal.text,
      status: goal.status,
      ...(goal.acceptance ? { acceptance: [...goal.acceptance] } : {}),
      ...(goal.evidence ? { evidence: { ...goal.evidence } } : {}),
    },
  }
}

export const summary = (goal: Info | undefined) => {
  if (!goal) return "No goal set"
  const all = criteria(goal)
  const done = all.filter((c) => c.evidence?.status === "met").length
  return `Goal ${goal.status}: ${goal.text}${all.length ? ` (${done}/${all.length} criteria met)` : ""}`
}
