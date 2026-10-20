export * as Harness from "./harness.js"

import { Schema, SchemaTransformation } from "effect"
import { durable, ephemeral, ID as EventID, inventory } from "./event.js"
import { SessionID } from "./session-id.js"
import { NonNegativeInt, optional } from "./schema.js"

export const ExecutionKind = Schema.Literals(["native", "harness"]).annotate({
  identifier: "Harness.ExecutionKind",
})
export type ExecutionKind = typeof ExecutionKind.Type

export const Provider = Schema.Literals(["codex", "claude"]).annotate({ identifier: "Harness.Provider" })
export type Provider = typeof Provider.Type

export const Binding = Schema.Struct({ provider: Provider }).annotate({ identifier: "Harness.Binding" })
export type Binding = typeof Binding.Type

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

/** Private server evidence used to distinguish an exact interaction retry from a competing reply. */
export const InteractionResponseFingerprint = Schema.String.check(Schema.isPattern(/^[a-f0-9]{64}$/)).pipe(
  Schema.brand("Harness.InteractionResponseFingerprint"),
)
export type InteractionResponseFingerprint = typeof InteractionResponseFingerprint.Type

const LegacyInteractionResponse = Schema.String.pipe(
  Schema.decodeTo(
    Schema.Undefined,
    SchemaTransformation.transform({
      // Legacy response text may be sensitive. It is accepted only to replay
      // the old fact and is discarded before it can cross a runtime boundary.
      decode: () => undefined,
      // V1 is replay-only. A placeholder preserves the historic wire shape if
      // an internal migration re-encodes one without recreating private input.
      encode: () => "",
    }),
  ),
)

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

/**
 * Protocol surfaces Supercode has explicitly implemented and probed. These
 * are capability labels, not provider CLI version ranges.
 */
export const Protocol = Schema.Literals(["codex-app-server", "claude-stream-json"]).annotate({
  identifier: "Harness.Protocol",
})
export type Protocol = typeof Protocol.Type

/** A normalized provider release identifier observed by the server-owned probe. */
export const ProviderVersion = Schema.String.check(
  Schema.isPattern(/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/),
).annotate({ identifier: "Harness.ProviderVersion" })
export type ProviderVersion = typeof ProviderVersion.Type

/**
 * A server-issued generation identifier for the effective harness configuration.
 * It is deliberately opaque: it is not a path, content hash, or profile/auth
 * fingerprint.
 */
export const ConfigurationRevision = Schema.String.check(Schema.isPattern(/^hcfg_[a-f0-9]{32}$/)).pipe(
  Schema.brand("Harness.ConfigurationRevision"),
)
export type ConfigurationRevision = typeof ConfigurationRevision.Type

/**
 * Product-level adapter contracts qualified by an observed provider version
 * and supported entrypoint. They are not a live authentication, model, or
 * provider-request preflight, and never expose raw provider capability maps.
 */
export const ProtocolCapability = Schema.Literals([
  "conversation-resume",
  "interaction-response",
  "steer",
  "worker-observation",
]).annotate({ identifier: "Harness.ProtocolCapability" })
export type ProtocolCapability = typeof ProtocolCapability.Type

/** The bounded readiness probe never performs a provider login or model call. */
export const AuthenticationEvidence = Schema.Literal("not-preflighted").annotate({
  identifier: "Harness.AuthenticationEvidence",
})
export type AuthenticationEvidence = typeof AuthenticationEvidence.Type

/**
 * Version and protocol facts returned only after a bounded server-side probe.
 * `not-preflighted` is deliberate: this proves neither login nor model access.
 */
export const ReadinessEvidence = Schema.Struct({
  version: ProviderVersion,
  authentication: AuthenticationEvidence,
  capabilities: Schema.Array(ProtocolCapability),
}).annotate({ identifier: "Harness.ReadinessEvidence" })
export type ReadinessEvidence = typeof ReadinessEvidence.Type

export const ReadyReadiness = Schema.Struct({
  state: Schema.Literal("ready"),
  protocol: Protocol,
  /** Older projected data can lack this; new probes and admitted launches require it. */
  evidence: ReadinessEvidence.pipe(optional),
}).annotate({ identifier: "Harness.ReadyReadiness" })
export type ReadyReadiness = typeof ReadyReadiness.Type

export const Readiness = Schema.Union(
  [
    ReadyReadiness,
    Schema.Struct({ state: Schema.Literal("unavailable"), reason: Schema.String.pipe(optional) }),
    Schema.Struct({ state: Schema.Literal("missing") }),
    Schema.Struct({ state: Schema.Literal("unusable") }),
    Schema.Struct({ state: Schema.Literal("incompatible") }),
    Schema.Struct({ state: Schema.Literal("authentication-required"), detail: Schema.String.pipe(optional) }),
    Schema.Struct({ state: Schema.Literal("configuration-required"), detail: Schema.String.pipe(optional) }),
  ],
  { mode: "oneOf" },
).annotate({ identifier: "Harness.Readiness" })
export type Readiness = typeof Readiness.Type

/**
 * Redacted launch configuration that is safe to retain in the durable log and
 * show to clients. It deliberately records no path, profile reference,
 * environment value, credential, raw probe output, or process handle.
 */
export const LaunchConfiguration = Schema.Struct({
  /**
   * Opaque effective server-configuration generation. It is optional so a
   * pre-generation v1 admission fact remains decodable.
   */
  revision: ConfigurationRevision.pipe(optional),
  executable: Schema.Literals(["configured", "provider-default"]),
  profile: Schema.Literals(["configured", "provider-default"]),
  environment: Schema.Literal("minimal-allowlist"),
}).annotate({ identifier: "Harness.LaunchConfiguration" })
export type LaunchConfiguration = typeof LaunchConfiguration.Type

/** Immutable, public-safe evidence captured at the exact launch admission. */
export const LaunchEvidence = Schema.Struct({
  configuration: LaunchConfiguration,
  protocol: Protocol,
  ...ReadinessEvidence.fields,
}).annotate({ identifier: "Harness.LaunchEvidence" })
export type LaunchEvidence = typeof LaunchEvidence.Type

export const Actions = Schema.Struct({
  submit: Schema.Boolean,
  interrupt: Schema.Boolean,
  respond: Schema.Boolean,
  /** Present only when the admitted launch proved it may accept a text steer. */
  steer: Schema.Boolean.pipe(optional),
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
  /** Evidence for the current or most recent launch, when that launch recorded it. */
  launchEvidence: LaunchEvidence.pipe(optional),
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

export const Launch = Schema.Struct({
  id: LaunchID,
  provider: Provider,
  status: Schema.Literals(["active", "ended", "recovery-required"]),
  reason: Schema.String.pipe(optional),
  exitCode: Schema.Int.pipe(optional),
  evidence: LaunchEvidence.pipe(optional),
}).annotate({ identifier: "Harness.Launch" })
export type Launch = typeof Launch.Type

export const Run = Schema.Struct({
  id: RunID,
  launchID: LaunchID,
  text: Schema.String,
  dispatch: Schema.Literals(["admitted", "intended", "acknowledged", "indeterminate"]),
  status: Schema.Literals(["succeeded", "failed", "interrupted"]).pipe(optional),
  reason: Schema.String.pipe(optional),
}).annotate({ identifier: "Harness.Run" })
export type Run = typeof Run.Type

export const InteractionState = Schema.Struct({
  ...InteractionRequest.fields,
  status: Schema.Literals(["pending", "settled", "cancelled"]),
  outcome: Schema.Literals(["accepted", "declined"]).pipe(optional),
}).annotate({ identifier: "Harness.InteractionState" })
export type InteractionState = typeof InteractionState.Type

export const WorkState = Schema.Struct({
  ...WorkItem.fields,
}).annotate({ identifier: "Harness.WorkState" })
export type WorkState = typeof WorkState.Type

/**
 * Durable state reconstructed from one ordered server read. It intentionally
 * excludes process identifiers, launch settings, credentials, and raw control
 * responses.
 */
export const Snapshot = Schema.Struct({
  sessionID: SessionID,
  provider: Provider,
  lifecycle: Lifecycle,
  freshness: Freshness,
  cursor: ReplayCursor.pipe(optional),
  recoveryReason: Schema.String.pipe(optional),
  conversation: ConversationInfo.pipe(optional),
  launch: Launch.pipe(optional),
  run: Run.pipe(optional),
  interactions: Schema.Array(InteractionState),
  work: Schema.Array(WorkState),
  transcript: Schema.Array(TranscriptEntry),
}).annotate({ identifier: "Harness.Snapshot" })
export type Snapshot = typeof Snapshot.Type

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
      schema: { ...Base, launchID: LaunchID, provider: Provider, evidence: LaunchEvidence.pipe(optional) },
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

    /**
     * Historical decoder for interaction settlements written before the
     * response fingerprint existed. `response` is retained solely so an old
     * durable row can be decoded; projectors must redact it before replay.
     */
    export const SettledV1 = durable({
      type: "harness.interaction.settled",
      durable: {
        aggregate: "sessionID",
        version: 1,
      },
      schema: {
        ...Base,
        interactionID: InteractionID,
        // Earlier in-development records used `outcome`; the first durable
        // contract used `response`. Both decode so existing local logs remain
        // readable, but neither can satisfy a retry fingerprint check.
        outcome: Schema.Literals(["accepted", "declined"]).pipe(optional),
        response: LegacyInteractionResponse.pipe(optional),
      },
    })
    export type SettledV1 = typeof SettledV1.Type

    export const Settled = durable({
      type: "harness.interaction.settled",
      durable: {
        aggregate: "sessionID",
        version: 2,
      },
      // The provider response itself never enters durable events or public
      // replay. This one-way fingerprint lets the server distinguish an exact
      // retry from a competing response without retaining the answer text.
      schema: {
        ...Base,
        interactionID: InteractionID,
        outcome: Schema.Literals(["accepted", "declined"]),
        responseFingerprint: InteractionResponseFingerprint,
      },
    })
    export type Settled = typeof Settled.Type

    /**
     * Live-only public wake-up after a private durable settlement. Clients
     * always refetch/replay for authority; this carries no answer or
     * fingerprint.
     */
    export const Resolved = ephemeral({
      type: "harness.interaction.resolved",
      schema: {
        ...Base,
        interactionID: InteractionID,
        outcome: Schema.Literals(["accepted", "declined"]),
      },
    })
    export type Resolved = typeof Resolved.Type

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
    Interaction.Resolved,
    Interaction.Cancelled,
    Work.Observed,
    Work.Settled,
  )
  // Settlement fingerprints are server-private. Durable replay needs both
  // versions, but public event streams receive the redacted replay facts.
  export const DurableDefinitions = inventory(
    ...Definitions.filter((definition) => definition.durability === "durable"),
    Interaction.Settled,
    Interaction.SettledV1,
  )
  export const EphemeralDefinitions = inventory(
    ...Definitions.filter((definition) => definition.durability === "ephemeral"),
  )
}

// Historical log entries preserve their original event version on decode and
// encode rather than being coerced into the current settlement contract.
const SettledV1Log = Schema.Struct({
  ...Event.Interaction.SettledV1.fields,
  durable: Schema.Struct({
    ...Event.Interaction.SettledV1.fields.durable.fields,
    version: Schema.Literal(1).pipe(Schema.brand("Event.Version")),
  }),
})
const SettledLog = Schema.Struct({
  ...Event.Interaction.Settled.fields,
  durable: Schema.Struct({
    ...Event.Interaction.Settled.fields.durable.fields,
    version: Schema.Literal(2).pipe(Schema.brand("Event.Version")),
  }),
})

export const DurableLog = Schema.Union(
  [
    ...Event.DurableDefinitions.filter(
      (definition) => definition !== Event.Interaction.Settled && definition !== Event.Interaction.SettledV1,
    ),
    SettledV1Log,
    SettledLog,
  ],
  { mode: "oneOf" },
).annotate({
  identifier: "Harness.Event.DurableLog",
})
export type DurableLog = typeof DurableLog.Type

const ReplayBound = Schema.Struct({ type: Schema.Literal(Event.Bound.type), data: Event.Bound.data })
const ReplayConversationIdentified = Schema.Struct({
  type: Schema.Literal(Event.Conversation.Identified.type),
  data: Event.Conversation.Identified.data,
})
const ReplayLaunchAdmitted = Schema.Struct({
  type: Schema.Literal(Event.Launch.Admitted.type),
  data: Event.Launch.Admitted.data,
})
const ReplayLaunchEnded = Schema.Struct({
  type: Schema.Literal(Event.Launch.Ended.type),
  data: Event.Launch.Ended.data,
})
const ReplayLaunchRecoveryRequired = Schema.Struct({
  type: Schema.Literal(Event.Launch.RecoveryRequired.type),
  data: Event.Launch.RecoveryRequired.data,
})
const ReplayRunAdmitted = Schema.Struct({
  type: Schema.Literal(Event.Run.Admitted.type),
  data: Event.Run.Admitted.data,
})
const ReplayRunDispatchIntended = Schema.Struct({
  type: Schema.Literal(Event.Run.DispatchIntended.type),
  data: Event.Run.DispatchIntended.data,
})
const ReplayRunDispatchAcknowledged = Schema.Struct({
  type: Schema.Literal(Event.Run.DispatchAcknowledged.type),
  data: Event.Run.DispatchAcknowledged.data,
})
const ReplayRunDispatchIndeterminate = Schema.Struct({
  type: Schema.Literal(Event.Run.DispatchIndeterminate.type),
  data: Event.Run.DispatchIndeterminate.data,
})
const ReplayRunTerminalized = Schema.Struct({
  type: Schema.Literal(Event.Run.Terminalized.type),
  data: Event.Run.Terminalized.data,
})
const ReplayTranscriptAppended = Schema.Struct({
  type: Schema.Literal(Event.Transcript.Appended.type),
  data: Event.Transcript.Appended.data,
})
const ReplayInteractionRequested = Schema.Struct({
  type: Schema.Literal(Event.Interaction.Requested.type),
  data: Event.Interaction.Requested.data,
})
const ReplayInteractionSettled = Schema.Struct({
  type: Schema.Literal(Event.Interaction.Settled.type),
  data: Schema.Struct({
    ...Base,
    interactionID: InteractionID,
    // Pre-fingerprint settlements may have no safe semantic outcome. The
    // replay contract keeps them settled without ever surfacing a raw answer.
    outcome: Schema.Literals(["accepted", "declined"]).pipe(optional),
  }),
})
const ReplayInteractionCancelled = Schema.Struct({
  type: Schema.Literal(Event.Interaction.Cancelled.type),
  data: Event.Interaction.Cancelled.data,
})
const ReplayWorkObserved = Schema.Struct({
  type: Schema.Literal(Event.Work.Observed.type),
  data: Event.Work.Observed.data,
})
const ReplayWorkSettled = Schema.Struct({
  type: Schema.Literal(Event.Work.Settled.type),
  data: Event.Work.Settled.data,
})

/** A compact, ordered durable fact used to reconcile a client after a snapshot. */
export const ReplayFact = Schema.Union(
  [
    ReplayBound,
    ReplayConversationIdentified,
    ReplayLaunchAdmitted,
    ReplayLaunchEnded,
    ReplayLaunchRecoveryRequired,
    ReplayRunAdmitted,
    ReplayRunDispatchIntended,
    ReplayRunDispatchAcknowledged,
    ReplayRunDispatchIndeterminate,
    ReplayRunTerminalized,
    ReplayTranscriptAppended,
    ReplayInteractionRequested,
    ReplayInteractionSettled,
    ReplayInteractionCancelled,
    ReplayWorkObserved,
    ReplayWorkSettled,
  ],
  { mode: "oneOf" },
).annotate({ identifier: "Harness.ReplayFact" })
export type ReplayFact = typeof ReplayFact.Type

export const LogEntry = Schema.Struct({
  seq: NonNegativeInt,
  eventID: EventID,
  event: ReplayFact,
  created: Schema.Finite,
}).annotate({ identifier: "Harness.LogEntry" })
export type LogEntry = typeof LogEntry.Type

/** Current public event stream. Historical settlement events are replay-only. */
export const Durable = Schema.Union(Event.Definitions, { mode: "oneOf" }).pipe(Schema.toTaggedUnion("type")).annotate({
  identifier: "Harness.Event.Durable",
})
export type DurableEvent = typeof Durable.Type
