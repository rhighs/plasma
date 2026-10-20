export * as HarnessProjector from "./projector.js"

import { and, eq } from "drizzle-orm"
import { Effect, Layer } from "effect"
import { Bus } from "../bus.js"
import { Database } from "../database/database.js"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { Harness } from "@supercode/schema/harness"
import type { Event } from "@supercode/schema/event"
import type { SessionID } from "@supercode/schema/session-id"
import {
  HarnessConversationTable,
  HarnessInteractionTable,
  HarnessLaunchTable,
  HarnessLogTable,
  HarnessRunTable,
  HarnessSessionTable,
  HarnessSnapshotTable,
  HarnessTranscriptTable,
  HarnessWorkTable,
} from "./sql.js"

type DatabaseService = Database.Interface["db"]
type DurableHarnessEvent = {
  readonly id: Event.ID
  readonly created: number
  readonly type: string
  readonly durable: { readonly seq: number }
  readonly data: { readonly sessionID: SessionID }
}

type InteractionResolutionEvent = DurableHarnessEvent & {
  readonly data: {
    readonly sessionID: SessionID
    readonly interactionID: Harness.InteractionID
  }
}

const layer = Layer.effectDiscard(
  Effect.gen(function* () {
    const bus = yield* Bus.Service
    const db = (yield* Database.Service).db
    yield* bus.project(Harness.Event.Bound, (event) => projectBound(db, event))
    yield* bus.project(Harness.Event.Conversation.Identified, (event) => projectConversation(db, event))
    yield* bus.project(Harness.Event.Launch.Admitted, (event) => projectLaunchAdmitted(db, event))
    yield* bus.project(Harness.Event.Launch.Ended, (event) => projectLaunchEnded(db, event))
    yield* bus.project(Harness.Event.Launch.RecoveryRequired, (event) => projectRecoveryRequired(db, event))
    yield* bus.project(Harness.Event.Run.Admitted, (event) => projectRunAdmitted(db, event))
    yield* bus.project(Harness.Event.Run.DispatchIntended, (event) => projectDispatchIntended(db, event))
    yield* bus.project(Harness.Event.Run.DispatchAcknowledged, (event) => projectDispatchAcknowledged(db, event))
    yield* bus.project(Harness.Event.Run.DispatchIndeterminate, (event) => projectDispatchIndeterminate(db, event))
    yield* bus.project(Harness.Event.Run.Terminalized, (event) => projectRunTerminalized(db, event))
    yield* bus.project(Harness.Event.Transcript.Appended, (event) => projectTranscript(db, event))
    yield* bus.project(Harness.Event.Interaction.Requested, (event) => projectInteractionRequested(db, event))
    yield* bus.project(Harness.Event.Interaction.SettledV1, (event) => projectInteractionSettledV1(db, event))
    yield* bus.project(Harness.Event.Interaction.Settled, (event) => projectInteractionSettled(db, event))
    yield* bus.project(Harness.Event.Interaction.Cancelled, (event) => projectInteractionCancelled(db, event))
    yield* bus.project(Harness.Event.Work.Observed, (event) => projectWorkObserved(db, event))
    yield* bus.project(Harness.Event.Work.Settled, (event) => projectWorkSettled(db, event))
  }),
)

function projectBound(db: DatabaseService, event: Event.Payload<typeof Harness.Event.Bound>) {
  return Effect.gen(function* () {
    yield* bind(db, event.data.sessionID, event.data.provider, event.created)
    if (!(yield* record(db, event))) return
    yield* updateSnapshot(db, event, { lifecycle: "ready" })
  })
}

function projectConversation(db: DatabaseService, event: Event.Payload<typeof Harness.Event.Conversation.Identified>) {
  return Effect.gen(function* () {
    yield* requireProvider(db, event.data.sessionID, event.data.conversation.provider)
    if (!(yield* record(db, event))) return
    yield* db
      .insert(HarnessConversationTable)
      .values({
        id: event.data.conversation.id,
        session_id: event.data.sessionID,
        provider: event.data.conversation.provider,
        time_identified: event.created,
      })
      .onConflictDoNothing()
      .run()
      .pipe(Effect.orDie)
    yield* updateSnapshot(db, event, { conversationID: event.data.conversation.id })
  })
}

function projectLaunchAdmitted(db: DatabaseService, event: Event.Payload<typeof Harness.Event.Launch.Admitted>) {
  return Effect.gen(function* () {
    yield* requireProvider(db, event.data.sessionID, event.data.provider)
    if (!(yield* record(db, event))) return
    yield* db
      .insert(HarnessLaunchTable)
      .values({
        id: event.data.launchID,
        session_id: event.data.sessionID,
        provider: event.data.provider,
        status: "active",
        time_admitted: event.created,
      })
      .onConflictDoNothing()
      .run()
      .pipe(Effect.orDie)
    yield* updateSnapshot(db, event, { lifecycle: "launching", launchID: event.data.launchID, recoveryReason: null })
  })
}

function projectLaunchEnded(db: DatabaseService, event: Event.Payload<typeof Harness.Event.Launch.Ended>) {
  return Effect.gen(function* () {
    yield* requireBinding(db, event.data.sessionID)
    if (!(yield* record(db, event))) return
    yield* db
      .update(HarnessLaunchTable)
      .set({
        status: "ended",
        reason: event.data.reason,
        exit_code: event.data.exitCode,
        time_ended: event.created,
      })
      .where(
        and(eq(HarnessLaunchTable.session_id, event.data.sessionID), eq(HarnessLaunchTable.id, event.data.launchID)),
      )
      .run()
      .pipe(Effect.orDie)
    yield* updateSnapshot(db, event, { lifecycle: "settled", launchID: event.data.launchID })
  })
}

function projectRecoveryRequired(
  db: DatabaseService,
  event: Event.Payload<typeof Harness.Event.Launch.RecoveryRequired>,
) {
  return Effect.gen(function* () {
    yield* requireBinding(db, event.data.sessionID)
    if (!(yield* record(db, event))) return
    yield* db
      .update(HarnessLaunchTable)
      .set({ status: "recovery-required", reason: event.data.reason, time_ended: event.created })
      .where(
        and(eq(HarnessLaunchTable.session_id, event.data.sessionID), eq(HarnessLaunchTable.id, event.data.launchID)),
      )
      .run()
      .pipe(Effect.orDie)
    yield* updateSnapshot(db, event, {
      lifecycle: "recovery-required",
      launchID: event.data.launchID,
      recoveryReason: event.data.reason,
    })
  })
}

function projectRunAdmitted(db: DatabaseService, event: Event.Payload<typeof Harness.Event.Run.Admitted>) {
  return Effect.gen(function* () {
    yield* requireBinding(db, event.data.sessionID)
    if (!(yield* record(db, event))) return
    const inserted = yield* db
      .insert(HarnessRunTable)
      .values({
        id: event.data.runID,
        session_id: event.data.sessionID,
        launch_id: event.data.launchID,
        text: event.data.text,
        dispatch: "admitted",
        time_admitted: event.created,
        time_updated: event.created,
      })
      .onConflictDoNothing()
      .returning({ id: HarnessRunTable.id, sessionID: HarnessRunTable.session_id })
      .get()
      .pipe(Effect.orDie)
    if (!inserted) {
      return yield* Effect.die(
        new Error(`Harness run ${event.data.runID} was already admitted by another durable event.`),
      )
    }
    yield* updateSnapshot(db, event, {
      lifecycle: "running",
      launchID: event.data.launchID,
      runID: event.data.runID,
      recoveryReason: null,
    })
  })
}

function projectDispatchIntended(db: DatabaseService, event: Event.Payload<typeof Harness.Event.Run.DispatchIntended>) {
  return projectDispatch(db, event, "intended", "running")
}

function projectDispatchAcknowledged(
  db: DatabaseService,
  event: Event.Payload<typeof Harness.Event.Run.DispatchAcknowledged>,
) {
  return projectDispatch(db, event, "acknowledged", "running")
}

function projectDispatchIndeterminate(
  db: DatabaseService,
  event: Event.Payload<typeof Harness.Event.Run.DispatchIndeterminate>,
) {
  return Effect.gen(function* () {
    yield* requireBinding(db, event.data.sessionID)
    if (!(yield* record(db, event))) return
    yield* db
      .update(HarnessRunTable)
      .set({ dispatch: "indeterminate", reason: event.data.reason, time_updated: event.created })
      .where(and(eq(HarnessRunTable.session_id, event.data.sessionID), eq(HarnessRunTable.id, event.data.runID)))
      .run()
      .pipe(Effect.orDie)
    yield* updateSnapshot(db, event, {
      lifecycle: "recovery-required",
      launchID: event.data.launchID,
      runID: event.data.runID,
      recoveryReason: event.data.reason,
    })
  })
}

function projectDispatch(
  db: DatabaseService,
  event:
    | Event.Payload<typeof Harness.Event.Run.DispatchIntended>
    | Event.Payload<typeof Harness.Event.Run.DispatchAcknowledged>,
  dispatch: "intended" | "acknowledged",
  lifecycle: "running",
) {
  return Effect.gen(function* () {
    yield* requireBinding(db, event.data.sessionID)
    if (!(yield* record(db, event))) return
    yield* db
      .update(HarnessRunTable)
      .set({ dispatch, time_updated: event.created })
      .where(and(eq(HarnessRunTable.session_id, event.data.sessionID), eq(HarnessRunTable.id, event.data.runID)))
      .run()
      .pipe(Effect.orDie)
    yield* updateSnapshot(db, event, {
      lifecycle,
      launchID: event.data.launchID,
      runID: event.data.runID,
      recoveryReason: null,
    })
  })
}

function projectRunTerminalized(db: DatabaseService, event: Event.Payload<typeof Harness.Event.Run.Terminalized>) {
  return Effect.gen(function* () {
    yield* requireBinding(db, event.data.sessionID)
    if (!(yield* record(db, event))) return
    yield* db
      .update(HarnessRunTable)
      .set({ status: event.data.status, time_updated: event.created })
      .where(and(eq(HarnessRunTable.session_id, event.data.sessionID), eq(HarnessRunTable.id, event.data.runID)))
      .run()
      .pipe(Effect.orDie)
    yield* updateSnapshot(db, event, { lifecycle: "settled", runID: event.data.runID, recoveryReason: null })
  })
}

function projectTranscript(db: DatabaseService, event: Event.Payload<typeof Harness.Event.Transcript.Appended>) {
  return Effect.gen(function* () {
    yield* requireBinding(db, event.data.sessionID)
    if (!(yield* record(db, event))) return
    yield* db
      .insert(HarnessTranscriptTable)
      .values({
        session_id: event.data.sessionID,
        run_id: event.data.transcript.runID,
        ordinal: event.data.transcript.ordinal,
        kind: event.data.transcript.kind,
        text: event.data.transcript.text,
        seq: event.durable.seq,
        time_created: event.created,
      })
      .onConflictDoNothing()
      .run()
      .pipe(Effect.orDie)
    yield* updateSnapshot(db, event, { lifecycle: "running", runID: event.data.transcript.runID })
  })
}

function projectInteractionRequested(
  db: DatabaseService,
  event: Event.Payload<typeof Harness.Event.Interaction.Requested>,
) {
  return Effect.gen(function* () {
    yield* requireBinding(db, event.data.sessionID)
    if (!(yield* record(db, event))) return
    yield* db
      .insert(HarnessInteractionTable)
      .values({
        id: event.data.interaction.id,
        session_id: event.data.sessionID,
        run_id: event.data.interaction.runID,
        kind: event.data.interaction.kind,
        prompt: event.data.interaction.prompt,
        status: "pending",
        time_requested: event.created,
        time_updated: event.created,
      })
      .onConflictDoNothing()
      .run()
      .pipe(Effect.orDie)
    yield* updateSnapshot(db, event, { lifecycle: "waiting", runID: event.data.interaction.runID })
  })
}

function projectInteractionSettled(
  db: DatabaseService,
  event: Event.Payload<typeof Harness.Event.Interaction.Settled>,
) {
  return projectInteractionResolution(db, event, "settled", {
    outcome: event.data.outcome,
    responseFingerprint: event.data.responseFingerprint,
    replay: { sessionID: event.data.sessionID, interactionID: event.data.interactionID, outcome: event.data.outcome },
  })
}

function projectInteractionSettledV1(
  db: DatabaseService,
  event: Event.Payload<typeof Harness.Event.Interaction.SettledV1>,
) {
  return projectInteractionResolution(db, event, "settled", {
    ...(event.data.outcome === undefined ? {} : { outcome: event.data.outcome }),
    // A v1 response may be private input. Replay only the terminal marker and
    // its safe semantic outcome when one was recorded.
    replay: {
      sessionID: event.data.sessionID,
      interactionID: event.data.interactionID,
      ...(event.data.outcome === undefined ? {} : { outcome: event.data.outcome }),
    },
  })
}

function projectInteractionCancelled(
  db: DatabaseService,
  event: Event.Payload<typeof Harness.Event.Interaction.Cancelled>,
) {
  return projectInteractionResolution(db, event, "cancelled")
}

function projectInteractionResolution(
  db: DatabaseService,
  event: InteractionResolutionEvent,
  status: "settled" | "cancelled",
  settlement?: {
    readonly outcome?: "accepted" | "declined"
    readonly responseFingerprint?: Harness.InteractionResponseFingerprint
    readonly replay?: Record<string, unknown>
  },
) {
  return Effect.gen(function* () {
    yield* requireBinding(db, event.data.sessionID)
    // Claim the pending interaction before emitting its public replay fact.
    // A provider cancellation can race a user answer; only the resolution that
    // changes the projection may enter the replay log.
    const resolved = yield* db
      .update(HarnessInteractionTable)
      .set({
        status,
        ...(settlement?.outcome === undefined ? {} : { outcome: settlement.outcome }),
        ...(settlement?.responseFingerprint === undefined
          ? {}
          : { response_fingerprint: settlement.responseFingerprint }),
        time_updated: event.created,
      })
      .where(
        and(
          eq(HarnessInteractionTable.session_id, event.data.sessionID),
          eq(HarnessInteractionTable.id, event.data.interactionID),
          eq(HarnessInteractionTable.status, "pending"),
        ),
      )
      .returning({ id: HarnessInteractionTable.id })
      .get()
      .pipe(Effect.orDie)
    if (!resolved) return
    if (!(yield* record(db, event, settlement?.replay))) return
    const snapshot = yield* db
      .select({ lifecycle: HarnessSnapshotTable.lifecycle })
      .from(HarnessSnapshotTable)
      .where(eq(HarnessSnapshotTable.session_id, event.data.sessionID))
      .get()
      .pipe(Effect.orDie)
    yield* updateSnapshot(db, event, snapshot?.lifecycle === "waiting" ? { lifecycle: "running" } : {})
  })
}

function projectWorkObserved(db: DatabaseService, event: Event.Payload<typeof Harness.Event.Work.Observed>) {
  return Effect.gen(function* () {
    yield* requireBinding(db, event.data.sessionID)
    if (!(yield* record(db, event))) return
    yield* db
      .insert(HarnessWorkTable)
      .values({
        id: event.data.work.id,
        session_id: event.data.sessionID,
        run_id: event.data.work.runID,
        parent_id: event.data.work.parentID,
        title: event.data.work.title,
        status: event.data.work.status,
        time_observed: event.created,
        time_updated: event.created,
      })
      .onConflictDoUpdate({
        target: HarnessWorkTable.id,
        set: {
          parent_id: event.data.work.parentID,
          title: event.data.work.title,
          status: event.data.work.status,
          time_updated: event.created,
        },
      })
      .run()
      .pipe(Effect.orDie)
    yield* updateSnapshot(db, event, { lifecycle: "running", runID: event.data.work.runID })
  })
}

function projectWorkSettled(db: DatabaseService, event: Event.Payload<typeof Harness.Event.Work.Settled>) {
  return Effect.gen(function* () {
    yield* requireBinding(db, event.data.sessionID)
    if (!(yield* record(db, event))) return
    yield* db
      .update(HarnessWorkTable)
      .set({ status: event.data.status, time_updated: event.created })
      .where(and(eq(HarnessWorkTable.session_id, event.data.sessionID), eq(HarnessWorkTable.id, event.data.workID)))
      .run()
      .pipe(Effect.orDie)
    yield* updateSnapshot(db, event, { lifecycle: "running" })
  })
}

function bind(db: DatabaseService, sessionID: SessionID, provider: Harness.Provider, time: number) {
  return Effect.gen(function* () {
    const inserted = yield* db
      .insert(HarnessSessionTable)
      .values({ session_id: sessionID, provider, time_created: time, time_updated: time })
      .onConflictDoNothing()
      .returning({ provider: HarnessSessionTable.provider })
      .get()
      .pipe(Effect.orDie)
    if (inserted || (yield* requireBinding(db, sessionID)) === provider) return
    return yield* Effect.die(new Error(`Harness provider changed for ${sessionID}`))
  })
}

function requireBinding(db: DatabaseService, sessionID: SessionID) {
  return Effect.gen(function* () {
    const row = yield* db
      .select({ provider: HarnessSessionTable.provider })
      .from(HarnessSessionTable)
      .where(eq(HarnessSessionTable.session_id, sessionID))
      .get()
      .pipe(Effect.orDie)
    if (!row) return yield* Effect.die(new Error(`Harness Session is not bound: ${sessionID}`))
    return row.provider
  })
}

function requireProvider(db: DatabaseService, sessionID: SessionID, provider: Harness.Provider) {
  return Effect.gen(function* () {
    const bound = yield* requireBinding(db, sessionID)
    if (bound === provider) return
    return yield* Effect.die(new Error(`Harness provider changed for ${sessionID}`))
  })
}

function record(db: DatabaseService, event: DurableHarnessEvent, data?: Record<string, unknown>) {
  return db
    .insert(HarnessLogTable)
    .values({
      session_id: event.data.sessionID,
      seq: event.durable.seq,
      event_id: event.id,
      type: event.type,
      data: data ?? (event.data as unknown as Record<string, unknown>),
      time_created: event.created,
    })
    .onConflictDoNothing()
    .returning({ seq: HarnessLogTable.seq })
    .get()
    .pipe(
      Effect.orDie,
      Effect.map((row) => row !== undefined),
    )
}

function updateSnapshot(
  db: DatabaseService,
  event: DurableHarnessEvent,
  input: {
    readonly lifecycle?: Harness.Lifecycle
    readonly conversationID?: Harness.ConversationID
    readonly launchID?: Harness.LaunchID
    readonly runID?: Harness.RunID
    readonly recoveryReason?: string | null
  },
) {
  const values = {
    session_id: event.data.sessionID,
    watermark: event.durable.seq,
    lifecycle: input.lifecycle ?? "ready",
    freshness: "fresh" as const,
    conversation_id: input.conversationID ?? null,
    launch_id: input.launchID ?? null,
    run_id: input.runID ?? null,
    recovery_reason: input.recoveryReason ?? null,
    time_updated: event.created,
  }
  return db
    .insert(HarnessSnapshotTable)
    .values(values)
    .onConflictDoUpdate({
      target: HarnessSnapshotTable.session_id,
      set: {
        watermark: values.watermark,
        freshness: values.freshness,
        time_updated: values.time_updated,
        ...(input.lifecycle ? { lifecycle: input.lifecycle } : {}),
        ...(input.conversationID ? { conversation_id: input.conversationID } : {}),
        ...(input.launchID ? { launch_id: input.launchID } : {}),
        ...(input.runID ? { run_id: input.runID } : {}),
        ...(input.recoveryReason !== undefined ? { recovery_reason: input.recoveryReason } : {}),
      },
    })
    .run()
    .pipe(Effect.orDie)
}

export const node = makeGlobalNode({ name: "harness-projector", layer, deps: [Bus.node, Database.node] })
