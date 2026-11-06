export * as Watch from "./watch.js"

import { Schema } from "effect"
import { ascending } from "./identifier.js"
import { NonNegativeInt, optional, statics } from "./schema.js"
import { SessionID } from "./session-id.js"

const IDSchema = Schema.String.check(Schema.isStartsWith("wch_")).pipe(Schema.brand("Watch.ID"))

export const ID = IDSchema.pipe(
  statics((schema: typeof IDSchema) => ({ create: (id?: string) => schema.make(id ?? "wch_" + ascending()) })),
)
export type ID = typeof ID.Type

/**
 * `running` supervises the command and queues matching output into the Session.
 * `paused` keeps reading and spooling output but injects nothing; the Session can
 * auto-resume it. `stopped` is terminal and the command is gone.
 */
export const State = Schema.Literals(["running", "paused", "stopped"])
export type State = typeof State.Type

export interface Info extends Schema.Schema.Type<typeof Info> {}
export const Info = Schema.Struct({
  id: ID,
  sessionID: SessionID,
  command: Schema.String,
  cwd: Schema.String,
  /** Regex a line must match to be watched; absent means any line matches. */
  pattern: optional(Schema.String),
  state: State,
  /** Why the watcher paused or stopped; absent while running. */
  reason: optional(Schema.String),
  /** Session inactivity after which the watcher pauses. Zero disables the pause. */
  idleTimeoutMs: NonNegativeInt,
  /** Runtime after which the watcher stops. Zero means no limit. */
  maxRuntimeMs: NonNegativeInt,
  /** Unexpected exits recovered with a restart while the watcher was running. */
  restarts: NonNegativeInt,
  /** Items queued into the Session. */
  injections: NonNegativeInt,
  /** Injections after which the watcher stops. Zero means no limit. */
  maxInjections: NonNegativeInt,
  /** Named workflow started with each injected batch as its input; absent means none. */
  workflow: optional(Schema.String),
  /** Workflow runs started by injected batches. */
  workflowRuns: NonNegativeInt,
  /** Matching lines the watched command has emitted. */
  matched: NonNegativeInt,
  /** Matching lines dropped by the lines-per-minute budget. */
  suppressed: NonNegativeInt,
  lastLine: optional(Schema.String),
  /** Absolute path of the file capturing the command's raw combined output. */
  spool: optional(Schema.String),
  /** Epoch milliseconds; the event payload stays JSON-shaped, so this is not a DateTime. */
  started: NonNegativeInt,
}).annotate({ identifier: "Watch.Info" })

export const StartInput = Schema.Struct({
  command: Schema.String,
  cwd: optional(Schema.String),
  pattern: optional(Schema.String),
  idleTimeoutMs: optional(NonNegativeInt),
  maxRuntimeMs: optional(NonNegativeInt),
  maxInjections: optional(NonNegativeInt),
  workflow: optional(Schema.String),
})
export interface StartInput extends Schema.Schema.Type<typeof StartInput> {}
