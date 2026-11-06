export * as Workflow from "./workflow.js"

import { Schema } from "effect"
import { ephemeral, inventory } from "./event.js"
import { ascending } from "./identifier.js"
import { NonNegativeInt, optional, statics } from "./schema.js"
import { SessionID } from "./session-id.js"

const RunIDSchema = Schema.String.check(Schema.isStartsWith("wfr_")).pipe(Schema.brand("Workflow.RunID"))

export const RunID = RunIDSchema.pipe(
  statics((schema: typeof RunIDSchema) => ({ create: (id?: string) => schema.make(id ?? "wfr_" + ascending()) })),
)
export type RunID = typeof RunID.Type

/** `waiting` holds on a person; `paused` stopped on request (Esc, pause, a server restart) and resumes on request. */
export const Status = Schema.Literals(["queued", "running", "waiting", "paused", "failed", "completed", "cancelled"])
export type Status = typeof Status.Type

export const terminal = (status: Status) => status === "completed" || status === "failed" || status === "cancelled"

/** `interrupted` steps stopped before settling (pause, Esc, restart) and run again on resume. */
export const StepState = Schema.Literals([
  "pending",
  "running",
  "waiting",
  "completed",
  "failed",
  "cancelled",
  "interrupted",
])
export type StepState = typeof StepState.Type

export const StepKind = Schema.Literals([
  "task",
  "shell",
  "verify",
  "approve",
  "phase",
  "log",
  "criterion",
  "message",
  "step",
])
export type StepKind = typeof StepKind.Type

export const AttemptReason = Schema.Literals(["stalled", "user-retry", "throttled"])
export type AttemptReason = typeof AttemptReason.Type

export const Source = Schema.Literals(["builtin", "project", "global", "dynamic"])
export type Source = typeof Source.Type

export const Step = Schema.Struct({
  runID: RunID,
  id: Schema.String,
  parentID: optional(Schema.String),
  kind: StepKind,
  title: Schema.String,
  state: StepState,
  attempt: Schema.Finite,
  input: optional(Schema.Unknown),
  result: optional(Schema.Unknown),
  error: optional(Schema.String),
  taskID: optional(Schema.String),
  /** 1-based order of the run's `agent()` calls. */
  index: optional(NonNegativeInt),
  /** The progress group: `opts.phase`, else the phase current when the agent was called. */
  phase: optional(Schema.String),
  agent: optional(Schema.String),
  /** The `providerID/modelID` the agent's child Session runs on. */
  model: optional(Schema.String),
  isolation: optional(Schema.Literal("worktree")),
  /** Tool calls across every attempt. */
  toolCalls: optional(NonNegativeInt),
  lastProgressAt: optional(Schema.Finite),
  /** Replayed from the run's journal on resume instead of running again. */
  cached: optional(Schema.Boolean),
  attemptReason: optional(AttemptReason),
  skipped: optional(Schema.Boolean),
  time: Schema.Struct({
    created: Schema.Finite,
    updated: Schema.Finite,
    started: optional(Schema.Finite),
    completed: optional(Schema.Finite),
  }),
}).annotate({ identifier: "Workflow.Step" })
export interface Step extends Schema.Schema.Type<typeof Step> {}

/**
 * Run-level rollup: agents the run has started, tokens spent so far, and a total projected from what settled
 * agents cost. Feeds the client's large-run warning; refreshed as steps settle.
 */
export const Projection = Schema.Struct({
  agents: NonNegativeInt,
  tokens: NonNegativeInt,
  projectedTokens: NonNegativeInt,
}).annotate({ identifier: "Workflow.Projection" })
export interface Projection extends Schema.Schema.Type<typeof Projection> {}

export const Run = Schema.Struct({
  id: RunID,
  sessionID: SessionID,
  workflow: Schema.String,
  source: Source,
  /** Where the run's script lives; set for dynamic runs and any definition backed by a file. */
  path: optional(Schema.String),
  input: optional(Schema.String),
  description: optional(Schema.String),
  args: optional(Schema.Unknown),
  status: Status,
  currentStep: optional(Schema.String),
  /** Why the run is paused, waiting, failed or cancelled. */
  reason: optional(Schema.String),
  result: optional(Schema.Unknown),
  error: optional(Schema.String),
  /** The nearest provider resume time any of the run's held tasks reported. */
  waitingUntil: optional(NonNegativeInt),
  projection: optional(Projection),
  time: Schema.Struct({
    created: Schema.Finite,
    updated: Schema.Finite,
    completed: optional(Schema.Finite),
  }),
}).annotate({ identifier: "Workflow.Run" })
export interface Run extends Schema.Schema.Type<typeof Run> {}

export const Phase = Schema.Struct({
  title: Schema.String,
  detail: optional(Schema.String),
}).annotate({ identifier: "Workflow.Phase" })
export interface Phase extends Schema.Schema.Type<typeof Phase> {}

export const Definition = Schema.Struct({
  name: Schema.String,
  description: optional(Schema.String),
  /** Phases the script declares up front; the workflow page lists them before the run reaches them. */
  phases: optional(Schema.Array(Phase)),
  source: Source,
  path: optional(Schema.String),
}).annotate({ identifier: "Workflow.Definition" })
export interface Definition extends Schema.Schema.Type<typeof Definition> {}

export const DesignRole = Schema.Struct({
  id: Schema.String,
  name: Schema.String,
  agent: optional(Schema.String),
  description: optional(Schema.String),
}).annotate({ identifier: "Workflow.DesignRole" })
export interface DesignRole extends Schema.Schema.Type<typeof DesignRole> {}

export const DesignRepair = Schema.Struct({
  task: Schema.String,
  max: Schema.Finite,
}).annotate({ identifier: "Workflow.DesignRepair" })
export interface DesignRepair extends Schema.Schema.Type<typeof DesignRepair> {}

export const DesignGate = Schema.Struct({
  kind: Schema.Literals(["review", "test", "approval"]),
  commands: optional(Schema.Array(Schema.String)),
  repair: optional(DesignRepair),
}).annotate({ identifier: "Workflow.DesignGate" })
export interface DesignGate extends Schema.Schema.Type<typeof DesignGate> {}

export const DesignTask = Schema.Struct({
  id: Schema.String,
  title: Schema.String,
  prompt: Schema.String,
  role: Schema.String,
  dependsOn: Schema.Array(Schema.String),
  gate: optional(DesignGate),
}).annotate({ identifier: "Workflow.DesignTask" })
export interface DesignTask extends Schema.Schema.Type<typeof DesignTask> {}

export const Design = Schema.Struct({
  name: Schema.String,
  description: optional(Schema.String),
  revision: Schema.Finite,
  roles: Schema.Array(DesignRole),
  tasks: Schema.Array(DesignTask),
  source: optional(Source),
}).annotate({ identifier: "Workflow.Design" })
export interface Design extends Schema.Schema.Type<typeof Design> {}

export const Detail = Schema.Struct({
  run: Run,
  steps: Schema.Array(Step),
}).annotate({ identifier: "Workflow.Detail" })
export interface Detail extends Schema.Schema.Type<typeof Detail> {}

export const StartInput = Schema.Struct({
  sessionID: SessionID,
  workflow: Schema.String,
  input: optional(Schema.String),
}).annotate({ identifier: "Workflow.StartInput" })
export interface StartInput extends Schema.Schema.Type<typeof StartInput> {}

const RunUpdated = ephemeral({ type: "workflow.run.updated", schema: { run: Run } })
const StepUpdated = ephemeral({ type: "workflow.step.updated", schema: { step: Step } })

export const Event = { RunUpdated, StepUpdated, Definitions: inventory(RunUpdated, StepUpdated) }
