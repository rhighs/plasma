export * as Harness from "./harness.js"

import { Schema } from "effect"
import { durable, inventory } from "./event.js"
import { SessionID } from "./session-id.js"
import { NonNegativeInt, optional } from "./schema.js"

export const ExecutionKind = Schema.Literals(["native", "harness"]).annotate({
  identifier: "Harness.ExecutionKind",
})
export type ExecutionKind = typeof ExecutionKind.Type

export const Provider = Schema.Literals(["codex", "claude"]).annotate({ identifier: "Harness.Provider" })
export type Provider = typeof Provider.Type

export const LaunchID = Schema.String.check(Schema.isStartsWith("hlaunch_")).pipe(Schema.brand("Harness.LaunchID"))
export type LaunchID = typeof LaunchID.Type

export const RunID = Schema.String.check(Schema.isStartsWith("hrun_")).pipe(Schema.brand("Harness.RunID"))
export type RunID = typeof RunID.Type

export const ConversationID = Schema.String.check(Schema.isStartsWith("hconv_")).pipe(
  Schema.brand("Harness.ConversationID"),
)
export type ConversationID = typeof ConversationID.Type

export const InteractionID = Schema.String.check(Schema.isStartsWith("hint_")).pipe(
  Schema.brand("Harness.InteractionID"),
)
export type InteractionID = typeof InteractionID.Type

export const WorkID = Schema.String.check(Schema.isStartsWith("hwork_")).pipe(Schema.brand("Harness.WorkID"))
export type WorkID = typeof WorkID.Type

export const Freshness = Schema.Literals(["initial-sync", "stale-reconciling", "fresh", "replay-failed"]).annotate({
  identifier: "Harness.Freshness",
})
export type Freshness = typeof Freshness.Type

export const Lifecycle = Schema.Literals([
  "ready",
  "launching",
  "running",
  "waiting",
  "stopping",
  "settled",
  "recovery-required",
]).annotate({ identifier: "Harness.Lifecycle" })
export type Lifecycle = typeof Lifecycle.Type

export const Readiness = Schema.Union(
  [
    Schema.Struct({ state: Schema.Literal("ready") }),
    Schema.Struct({ state: Schema.Literal("unavailable"), reason: Schema.String.pipe(optional) }),
    Schema.Struct({ state: Schema.Literal("authentication-required"), detail: Schema.String.pipe(optional) }),
    Schema.Struct({ state: Schema.Literal("configuration-required"), detail: Schema.String.pipe(optional) }),
  ],
  { mode: "oneOf" },
).annotate({ identifier: "Harness.Readiness" })
export type Readiness = typeof Readiness.Type

export const Actions = Schema.Struct({
  submit: Schema.Boolean,
  interrupt: Schema.Boolean,
  respond: Schema.Boolean,
  recover: Schema.Boolean,
  retry: Schema.Boolean,
  newRun: Schema.Boolean,
}).annotate({ identifier: "Harness.Actions" })
export type Actions = typeof Actions.Type

/**
 * Public server-owned state. It deliberately exposes neither credentials nor
 * inherited environment values; clients receive only actionable readiness.
 */
export const CapabilitySnapshot = Schema.Struct({
  provider: Provider,
  readiness: Readiness,
  lifecycle: Lifecycle,
  actions: Actions,
  freshness: Freshness.pipe(optional),
}).annotate({ identifier: "Harness.CapabilitySnapshot" })
export type CapabilitySnapshot = typeof CapabilitySnapshot.Type

export const ReplayCursor = Schema.Struct({
  sessionID: SessionID,
  watermark: NonNegativeInt,
}).annotate({ identifier: "Harness.ReplayCursor" })
export type ReplayCursor = typeof ReplayCursor.Type

export const ConversationInfo = Schema.Struct({
  id: ConversationID,
  provider: Provider,
}).annotate({ identifier: "Harness.Conversation" })
export type ConversationInfo = typeof ConversationInfo.Type
export const Conversation = ConversationInfo

export const TranscriptEntry = Schema.Struct({
  runID: RunID,
  ordinal: NonNegativeInt,
  kind: Schema.Literals(["input", "output", "reasoning", "tool", "status"]),
  text: Schema.String,
}).annotate({ identifier: "Harness.Transcript" })
export type TranscriptEntry = typeof TranscriptEntry.Type
export const Transcript = TranscriptEntry

export const InteractionRequest = Schema.Struct({
  id: InteractionID,
  runID: RunID,
  kind: Schema.Literals(["permission", "question", "approval"]),
  prompt: Schema.String,
}).annotate({ identifier: "Harness.Interaction" })
export type InteractionRequest = typeof InteractionRequest.Type
export const Interaction = InteractionRequest

export const WorkItem = Schema.Struct({
  id: WorkID,
  runID: RunID,
  parentID: WorkID.pipe(optional),
  title: Schema.String,
  status: Schema.Literals(["running", "settled", "failed"]),
}).annotate({ identifier: "Harness.Work" })
export type WorkItem = typeof WorkItem.Type
export const Work = WorkItem

const Base = { sessionID: SessionID }
const options = {
  durable: {
    aggregate: "sessionID",
    version: 1,
  },
} as const

export namespace Event {
  export const Bound = durable({
    type: "harness.bound",
    ...options,
    schema: { ...Base, provider: Provider },
  })
  export type Bound = typeof Bound.Type

  export namespace Conversation {
    export const Identified = durable({
      type: "harness.conversation.identified",
      ...options,
      schema: { ...Base, conversation: ConversationInfo },
    })
    export type Identified = typeof Identified.Type
  }

  export namespace Launch {
    export const Admitted = durable({
      type: "harness.launch.admitted",
      ...options,
      schema: { ...Base, launchID: LaunchID, provider: Provider },
    })
    export type Admitted = typeof Admitted.Type

    export const Ended = durable({
      type: "harness.launch.ended",
      ...options,
      schema: {
        ...Base,
        launchID: LaunchID,
        reason: Schema.Literals(["exited", "interrupted", "failed"]),
        exitCode: Schema.NullOr(Schema.Int),
      },
    })
    export type Ended = typeof Ended.Type

    export const RecoveryRequired = durable({
      type: "harness.launch.recovery-required",
      ...options,
      schema: { ...Base, launchID: LaunchID, reason: Schema.String },
    })
    export type RecoveryRequired = typeof RecoveryRequired.Type
  }

  export namespace Run {
    export const Admitted = durable({
      type: "harness.run.admitted",
      ...options,
      schema: { ...Base, runID: RunID, launchID: LaunchID, text: Schema.String },
    })
    export type Admitted = typeof Admitted.Type

    export const DispatchIntended = durable({
      type: "harness.run.dispatch-intended",
      ...options,
      schema: { ...Base, runID: RunID, launchID: LaunchID },
    })
    export type DispatchIntended = typeof DispatchIntended.Type

    export const DispatchAcknowledged = durable({
      type: "harness.run.dispatch-acknowledged",
      ...options,
      schema: { ...Base, runID: RunID, launchID: LaunchID },
    })
    export type DispatchAcknowledged = typeof DispatchAcknowledged.Type

    export const DispatchIndeterminate = durable({
      type: "harness.run.dispatch-indeterminate",
      ...options,
      schema: { ...Base, runID: RunID, launchID: LaunchID, reason: Schema.String },
    })
    export type DispatchIndeterminate = typeof DispatchIndeterminate.Type

    export const Terminalized = durable({
      type: "harness.run.terminalized",
      ...options,
      schema: { ...Base, runID: RunID, status: Schema.Literals(["succeeded", "failed", "interrupted"]) },
    })
    export type Terminalized = typeof Terminalized.Type
  }

  export namespace Transcript {
    export const Appended = durable({
      type: "harness.transcript.appended",
      ...options,
      schema: { ...Base, transcript: TranscriptEntry },
    })
    export type Appended = typeof Appended.Type
  }

  export namespace Interaction {
    export const Requested = durable({
      type: "harness.interaction.requested",
      ...options,
      schema: { ...Base, interaction: InteractionRequest },
    })
    export type Requested = typeof Requested.Type

    export const Settled = durable({
      type: "harness.interaction.settled",
      ...options,
      schema: { ...Base, interactionID: InteractionID, response: Schema.String },
    })
    export type Settled = typeof Settled.Type

    export const Cancelled = durable({
      type: "harness.interaction.cancelled",
      ...options,
      schema: { ...Base, interactionID: InteractionID },
    })
    export type Cancelled = typeof Cancelled.Type
  }

  export namespace Work {
    export const Observed = durable({
      type: "harness.work.observed",
      ...options,
      schema: { ...Base, work: WorkItem },
    })
    export type Observed = typeof Observed.Type

    export const Settled = durable({
      type: "harness.work.settled",
      ...options,
      schema: { ...Base, workID: WorkID, status: Schema.Literals(["settled", "failed"]) },
    })
    export type Settled = typeof Settled.Type
  }

  export const Definitions = inventory(
    Bound,
    Conversation.Identified,
    Launch.Admitted,
    Launch.Ended,
    Launch.RecoveryRequired,
    Run.Admitted,
    Run.DispatchIntended,
    Run.DispatchAcknowledged,
    Run.DispatchIndeterminate,
    Run.Terminalized,
    Transcript.Appended,
    Interaction.Requested,
    Interaction.Settled,
    Interaction.Cancelled,
    Work.Observed,
    Work.Settled,
  )
  export const DurableDefinitions = Definitions
}

export const DurableLog = Schema.Union(Event.DurableDefinitions, { mode: "oneOf" }).annotate({
  identifier: "Harness.Event.DurableLog",
})
export type DurableLog = typeof DurableLog.Type

export const Durable = DurableLog.pipe(Schema.toTaggedUnion("type")).annotate({
  identifier: "Harness.Event.Durable",
})
export type DurableEvent = typeof Durable.Type
