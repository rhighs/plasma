export * as SessionGoal from "./session-goal.js"

import { Option, Schema } from "effect"
import { optional } from "./schema.js"

export const Status = Schema.Literals(["active", "paused", "completed"])
export type Status = typeof Status.Type

/**
 * A goal the user set for a Session, kept in Session metadata under `goal`. An active goal is part of the agent's
 * instructions and may be continued automatically for a bounded number of steps; only the user completes it.
 */
export const Info = Schema.Struct({
  text: Schema.String,
  status: Status,
  acceptance: Schema.Array(Schema.String).pipe(optional),
}).annotate({ identifier: "SessionGoal.Info" })
export interface Info extends Schema.Schema.Type<typeof Info> {}

export const key = "goal"

/** Marks the synthetic messages that start or continue work on a goal, under `metadata.goal`. */
export const Mark = Schema.Literals(["start", "continue"])
export type Mark = typeof Mark.Type

/** The line an agent ends its reply with when it believes the goal is achieved. */
export const COMPLETE = "GOAL COMPLETE"

const decode = Schema.decodeUnknownOption(Info)
const decodeMark = Schema.decodeUnknownOption(Mark)

export const fromMetadata = (metadata: Readonly<Record<string, unknown>> | undefined) =>
  Option.getOrUndefined(decode(metadata?.[key]))

export const markOf = (metadata: Readonly<Record<string, unknown>> | undefined) =>
  Option.getOrUndefined(decodeMark(metadata?.[key]))
