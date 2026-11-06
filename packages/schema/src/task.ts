export * as Task from "./task.js"

import { Schema } from "effect"
import { ephemeral, inventory } from "./event.js"
import { ascending } from "./identifier.js"
import { Money } from "./money.js"
import { AbsolutePath, NonNegativeInt, optional, statics } from "./schema.js"
import { SessionID } from "./session-id.js"
import { TokenUsage } from "./token-usage.js"

const IDSchema = Schema.String.check(Schema.isStartsWith("tsk_")).pipe(Schema.brand("Task.ID"))

export const ID = IDSchema.pipe(
  statics((schema: typeof IDSchema) => ({ create: (id?: string) => schema.make(id ?? "tsk_" + ascending()) })),
)
export type ID = typeof ID.Type

/**
 * `blocked` waits on unfinished dependencies, `ready` has none left and nobody working on it, `waiting` is running
 * but held on a person (a permission, a question or an approval).
 */
export const Status = Schema.Literals([
  "pending",
  "blocked",
  "ready",
  "running",
  "waiting",
  "completed",
  "failed",
  "cancelled",
  "timed_out",
])
export type Status = typeof Status.Type

export const terminal = (status: Status) =>
  status === "completed" || status === "failed" || status === "cancelled" || status === "timed_out"

export const Isolation = Schema.Literal("worktree")
export type Isolation = typeof Isolation.Type

export const Worktree = Schema.Struct({
  directory: AbsolutePath,
  branch: optional(Schema.String),
  /** The commit the worktree started from, to tell committed work apart. */
  base: optional(Schema.String),
  kept: optional(Schema.Boolean),
}).annotate({ identifier: "Task.Worktree" })
export interface Worktree extends Schema.Schema.Type<typeof Worktree> {}

export const WorkflowRef = Schema.Struct({
  runID: Schema.String,
  stepID: Schema.String,
}).annotate({ identifier: "Task.WorkflowRef" })
export interface WorkflowRef extends Schema.Schema.Type<typeof WorkflowRef> {}

/** What the task's child Session has spent so far, joined at read time. */
export const Usage = Schema.Struct({
  cost: Money.USD,
  tokens: TokenUsage.Info,
}).annotate({ identifier: "Task.Usage" })
export interface Usage extends Schema.Schema.Type<typeof Usage> {}

export const Info = Schema.Struct({
  id: ID,
  title: Schema.String,
  description: optional(Schema.String),
  /** The Session that created the task and receives its result. */
  parentID: SessionID,
  /** The Session working on the task: a child Session the runtime started, or the participant that claimed it. */
  sessionID: optional(SessionID),
  owner: optional(Schema.String),
  status: Status,
  dependencies: Schema.Array(ID),
  agent: optional(Schema.String),
  model: optional(Schema.String),
  background: Schema.Boolean,
  isolation: optional(Isolation),
  worktree: optional(Worktree),
  workflow: optional(WorkflowRef),
  teamID: optional(Schema.String),
  /** Child Session spend. Absent until the Session records usage. */
  usage: optional(Usage),
  /** The workflow step's attempt for a workflow task, or the runtime attempt count otherwise. */
  attempt: optional(NonNegativeInt),
  /** Runtime only: no observed progress for the stall window. Cleared by progress or a restart. */
  stalled: optional(Schema.Boolean),
  /** Runtime only: the current attempt replaced one that stalled. Cleared by a restart that was not a stall. */
  stallRestarted: optional(Schema.Boolean),
  /** Runtime only: when a provider asked the task to wait, so it is held instead of stalling. */
  waitingUntil: optional(NonNegativeInt),
  result: optional(Schema.String),
  error: optional(Schema.String),
  time: Schema.Struct({
    created: Schema.Finite,
    updated: Schema.Finite,
    started: optional(Schema.Finite),
    completed: optional(Schema.Finite),
  }),
}).annotate({ identifier: "Task.Info" })
export interface Info extends Schema.Schema.Type<typeof Info> {}

export const CreateInput = Schema.Struct({
  title: Schema.String,
  description: optional(Schema.String),
  dependencies: optional(Schema.Array(ID)),
  owner: optional(Schema.String),
  agent: optional(Schema.String),
  model: optional(Schema.String),
  teamID: optional(Schema.String),
}).annotate({ identifier: "Task.CreateInput" })
export interface CreateInput extends Schema.Schema.Type<typeof CreateInput> {}

export const UpdateInput = Schema.Struct({
  status: optional(Schema.Literals(["ready", "running", "completed", "failed", "cancelled"])),
  owner: optional(Schema.String),
  result: optional(Schema.String),
  error: optional(Schema.String),
}).annotate({ identifier: "Task.UpdateInput" })
export interface UpdateInput extends Schema.Schema.Type<typeof UpdateInput> {}

const Updated = ephemeral({ type: "task.updated", schema: { task: Info } })

export const Event = { Updated, Definitions: inventory(Updated) }
