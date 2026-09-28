export * as SessionGoal from "./session-goal.js"

import { Option, Schema } from "effect"
import { optional } from "./schema.js"

export const Status = Schema.Literals(["active", "paused", "completed"])
export type Status = typeof Status.Type

export const CriterionStatus = Schema.Literals(["met", "unmet"])
export type CriterionStatus = typeof CriterionStatus.Type

/** What an agent or workflow found about one acceptance criterion. It never completes the goal by itself. */
export const Evidence = Schema.Struct({
  status: CriterionStatus,
  evidence: Schema.String,
  source: Schema.String.pipe(optional),
  time: Schema.Finite,
}).annotate({ identifier: "SessionGoal.Evidence" })
export interface Evidence extends Schema.Schema.Type<typeof Evidence> {}

/**
 * A goal the user set for a Session, kept in Session metadata under `goal`. An active goal is part of the agent's
 * instructions. Agents and workflows record evidence against its acceptance criteria, keyed by criterion text; only
 * the user completes the goal unless `goal.auto_complete` is configured.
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

/** The line that ends automatic goal continuation (`goal.auto_continue`); it never completes the goal. */
export const COMPLETE = "GOAL COMPLETE"

const decode = Schema.decodeUnknownOption(Info)
const decodeMark = Schema.decodeUnknownOption(Mark)

export const fromMetadata = (metadata: Readonly<Record<string, unknown>> | undefined) =>
  Option.getOrUndefined(decode(metadata?.[key]))

export const markOf = (metadata: Readonly<Record<string, unknown>> | undefined) =>
  Option.getOrUndefined(decodeMark(metadata?.[key]))
