export * as HarnessStore from "./store.js"

import { and, asc, eq, gt, inArray } from "drizzle-orm"
import { Context, Effect, Layer, Option, Schema } from "effect"
import { Harness } from "@supercode/schema/harness"
import type { Event } from "@supercode/schema/event"
import type { SessionID } from "@supercode/schema/session-id"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { Database } from "../database/database.js"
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

export interface Binding {
  readonly sessionID: SessionID
  readonly provider: Harness.Provider
}

export interface LogEntry {
  readonly sessionID: SessionID
  readonly seq: number
  readonly eventID: Event.ID
  readonly event: Harness.ReplayFact
  readonly created: number
}

export interface Launch {
  readonly id: Harness.LaunchID
  readonly provider: Harness.Provider
  readonly status: "active" | "ended" | "recovery-required"
  readonly reason?: string
  readonly exitCode?: number
  readonly evidence?: Harness.LaunchEvidence
}

export interface Run {
  readonly id: Harness.RunID
  readonly launchID: Harness.LaunchID
  readonly text: string
  readonly dispatch: "admitted" | "intended" | "acknowledged" | "indeterminate"
  readonly status?: "succeeded" | "failed" | "interrupted"
  readonly reason?: string
}

/** A durable run identity is global, so admission must retain its owning Session. */
export interface StoredRun {
  readonly sessionID: SessionID
  readonly run: Run
}

export interface Interaction {
  readonly id: Harness.InteractionID
  readonly runID: Harness.RunID
  readonly kind: Harness.InteractionRequest["kind"]
  readonly prompt: string
  readonly status: "pending" | "settled" | "cancelled"
  readonly outcome?: "accepted" | "declined"
  /** Never crosses the public Runtime boundary. */
  readonly responseFingerprint?: Harness.InteractionResponseFingerprint
}

export interface Work {
  readonly id: Harness.WorkID
  readonly runID: Harness.RunID
  readonly parentID?: Harness.WorkID
  readonly title: string
  readonly status: Harness.WorkItem["status"]
}

export interface Snapshot {
  readonly sessionID: SessionID
  readonly provider: Harness.Provider
  readonly lifecycle: Harness.Lifecycle
  readonly freshness: Harness.Freshness
  readonly cursor?: Harness.ReplayCursor
  readonly recoveryReason?: string
  readonly conversation?: Harness.ConversationInfo
  readonly launch?: Launch
  readonly run?: Run
  readonly interactions: readonly Interaction[]
  readonly work: readonly Work[]
  readonly transcript: readonly Harness.TranscriptEntry[]
}

export interface Interface {
  readonly binding: (sessionID: SessionID) => Effect.Effect<Binding | undefined>
  readonly get: (sessionID: SessionID) => Effect.Effect<Snapshot | undefined>
  /** Sessions whose durable harness projection represents active or waiting work. */
  readonly active: Effect.Effect<ReadonlySet<SessionID>>
  /** Reads a current projection and its replay watermark from one durable point. */
  readonly current: (sessionID: SessionID) => Effect.Effect<Snapshot | undefined>
  /** Finds an admitted run by its caller-supplied global id, including after restart. */
  readonly run: (runID: Harness.RunID) => Effect.Effect<StoredRun | undefined>
  readonly log: (input: {
    readonly sessionID: SessionID
    readonly after?: number
    readonly limit?: number
  }) => Effect.Effect<readonly LogEntry[]>
  /**
   * Reads only the replay page and its cursor validity from one durable point.
   * It deliberately does not reconstruct the public snapshot.
   */
  readonly replay: (input: {
    readonly sessionID: SessionID
    readonly after?: Harness.ReplayCursor
    readonly limit?: number
  }) => Effect.Effect<
    | {
        readonly provider: Harness.Provider
        readonly log: readonly LogEntry[]
        readonly expired: boolean
      }
    | undefined
  >
  /**
   * Reads one durable point: the reconstructed snapshot and replay facts after
   * a caller cursor use the same database transaction. A future cursor is
   * expired and must be replaced by the returned snapshot.
   */
  readonly read: (input: {
    readonly sessionID: SessionID
    readonly after?: Harness.ReplayCursor
    readonly limit?: number
  }) => Effect.Effect<
    | {
        readonly snapshot: Snapshot
        readonly log: readonly LogEntry[]
        readonly expired: boolean
      }
    | undefined
  >
}

export class Service extends Context.Service<Service, Interface>()("@supercode/HarnessStore") {}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const db = (yield* Database.Service).db
    const decodeReplayFact = Schema.decodeUnknownOption(Harness.ReplayFact)
    return Service.of({
      binding: (sessionID) => binding(db, sessionID),
      get: (sessionID) => snapshot(db, sessionID),
      active: active(db),
      current: (sessionID) => db.transaction(() => snapshot(db, sessionID)).pipe(Effect.orDie),
      run: (runID) => run(db, runID),
      log: (input) => log(db, decodeReplayFact, input),
      replay: (input) => db.transaction(() => replay(db, decodeReplayFact, input)).pipe(Effect.orDie),
      read: (input) =>
        db
          .transaction(() =>
            Effect.gen(function* () {
              const current = yield* snapshot(db, input.sessionID)
              if (!current) return undefined
              const replay = yield* log(db, decodeReplayFact, {
                sessionID: input.sessionID,
                ...(input.after === undefined ? {} : { after: input.after.watermark }),
                ...(input.limit === undefined ? {} : { limit: input.limit }),
              })
              return {
                snapshot: current,
                log: replay,
                expired:
                  input.after !== undefined &&
                  (input.after.sessionID !== input.sessionID ||
                    input.after.watermark > (current.cursor?.watermark ?? -1)),
              }
            }),
          )
          .pipe(Effect.orDie),
    })
  }),
)

function active(db: Database.Interface["db"]) {
  return db
    .select({ sessionID: HarnessSnapshotTable.session_id })
    .from(HarnessSnapshotTable)
    .where(inArray(HarnessSnapshotTable.lifecycle, ["launching", "running", "waiting"]))
    .all()
    .pipe(
      Effect.orDie,
      Effect.map((rows) => new Set(rows.map((row) => row.sessionID))),
    )
}

const replay = Effect.fn("HarnessStore.replay")(function* (
  db: Database.Interface["db"],
  decodeReplayFact: ReturnType<typeof Schema.decodeUnknownOption<typeof Harness.ReplayFact>>,
  input: {
    readonly sessionID: SessionID
    readonly after?: Harness.ReplayCursor
    readonly limit?: number
  },
) {
  const current = yield* binding(db, input.sessionID)
  if (!current) return undefined
  const state = yield* db
    .select({ watermark: HarnessSnapshotTable.watermark })
    .from(HarnessSnapshotTable)
    .where(eq(HarnessSnapshotTable.session_id, input.sessionID))
    .get()
    .pipe(Effect.orDie)
  const entries = yield* log(db, decodeReplayFact, {
    sessionID: input.sessionID,
    ...(input.after === undefined ? {} : { after: input.after.watermark }),
    ...(input.limit === undefined ? {} : { limit: input.limit }),
  })
  return {
    provider: current.provider,
    log: entries,
    expired:
      input.after !== undefined &&
      (input.after.sessionID !== input.sessionID || input.after.watermark > (state?.watermark ?? -1)),
  }
})

const log = Effect.fn("HarnessStore.log")(function* (
  db: Database.Interface["db"],
  decodeReplayFact: ReturnType<typeof Schema.decodeUnknownOption<typeof Harness.ReplayFact>>,
  input: { readonly sessionID: SessionID; readonly after?: number; readonly limit?: number },
) {
  const query = db
    .select()
    .from(HarnessLogTable)
    .where(
      and(
        eq(HarnessLogTable.session_id, input.sessionID),
        input.after === undefined ? undefined : gt(HarnessLogTable.seq, input.after),
      ),
    )
    .orderBy(asc(HarnessLogTable.seq))
  const rows = yield* (input.limit === undefined ? query.all() : query.limit(input.limit).all()).pipe(Effect.orDie)
  return yield* Effect.forEach(rows, (row) => {
    const event = Option.getOrUndefined(decodeReplayFact({ type: row.type, data: row.data }))
    if (!event) return Effect.die(new Error(`Invalid persisted harness event: ${row.event_id}`))
    return Effect.succeed({
      sessionID: row.session_id,
      seq: row.seq,
      eventID: row.event_id,
      event,
      created: row.time_created,
    } satisfies LogEntry)
  })
})

function binding(db: Database.Interface["db"], sessionID: SessionID) {
  return db
    .select()
    .from(HarnessSessionTable)
    .where(eq(HarnessSessionTable.session_id, sessionID))
    .get()
    .pipe(
      Effect.orDie,
      Effect.map((row) => (row ? { sessionID: row.session_id, provider: row.provider } : undefined)),
    )
}

function run(db: Database.Interface["db"], runID: Harness.RunID) {
  return db
    .select()
    .from(HarnessRunTable)
    .where(eq(HarnessRunTable.id, runID))
    .get()
    .pipe(
      Effect.orDie,
      Effect.map((row) =>
        row
          ? {
              sessionID: row.session_id,
              run: {
                id: row.id,
                launchID: row.launch_id,
                text: row.text,
                dispatch: row.dispatch,
                ...(row.status !== null ? { status: row.status } : {}),
                ...(row.reason !== null ? { reason: row.reason } : {}),
              },
            }
          : undefined,
      ),
    )
}

function snapshot(db: Database.Interface["db"], sessionID: SessionID) {
  return Effect.gen(function* () {
    const current = yield* binding(db, sessionID)
    if (!current) return undefined
    const state = yield* db
      .select()
      .from(HarnessSnapshotTable)
      .where(eq(HarnessSnapshotTable.session_id, sessionID))
      .get()
      .pipe(Effect.orDie)
    const conversation = state?.conversation_id
      ? yield* db
          .select()
          .from(HarnessConversationTable)
          .where(eq(HarnessConversationTable.id, state.conversation_id))
          .get()
          .pipe(Effect.orDie)
      : undefined
    const launch = state?.launch_id
      ? yield* db
          .select()
          .from(HarnessLaunchTable)
          .where(eq(HarnessLaunchTable.id, state.launch_id))
          .get()
          .pipe(Effect.orDie)
      : undefined
    const evidence = launch === undefined ? undefined : yield* launchEvidence(db, sessionID, launch.id)
    const run = state?.run_id
      ? yield* db.select().from(HarnessRunTable).where(eq(HarnessRunTable.id, state.run_id)).get().pipe(Effect.orDie)
      : undefined
    const interactions = yield* db
      .select()
      .from(HarnessInteractionTable)
      .where(eq(HarnessInteractionTable.session_id, sessionID))
      .orderBy(asc(HarnessInteractionTable.time_requested))
      .all()
      .pipe(Effect.orDie)
    const work = yield* db
      .select()
      .from(HarnessWorkTable)
      .where(eq(HarnessWorkTable.session_id, sessionID))
      .orderBy(asc(HarnessWorkTable.time_observed))
      .all()
      .pipe(Effect.orDie)
    const transcript = yield* db
      .select()
      .from(HarnessTranscriptTable)
      .where(eq(HarnessTranscriptTable.session_id, sessionID))
      .orderBy(asc(HarnessTranscriptTable.seq))
      .all()
      .pipe(Effect.orDie)

    return {
      sessionID,
      provider: current.provider,
      lifecycle: state?.lifecycle ?? "ready",
      freshness: state?.freshness ?? "initial-sync",
      ...(state && state.watermark >= 0
        ? { cursor: Harness.ReplayCursor.make({ sessionID, watermark: state.watermark }) }
        : {}),
      ...(state && state.recovery_reason !== null ? { recoveryReason: state.recovery_reason } : {}),
      ...(conversation ? { conversation: { id: conversation.id, provider: conversation.provider } } : {}),
      ...(launch
        ? {
            launch: {
              id: launch.id,
              provider: launch.provider,
              status: launch.status,
              ...(launch.reason !== null ? { reason: launch.reason } : {}),
              ...(launch.exit_code !== null ? { exitCode: launch.exit_code } : {}),
              ...(evidence === undefined ? {} : { evidence }),
            },
          }
        : {}),
      ...(run
        ? {
            run: {
              id: run.id,
              launchID: run.launch_id,
              text: run.text,
              dispatch: run.dispatch,
              ...(run.status !== null ? { status: run.status } : {}),
              ...(run.reason !== null ? { reason: run.reason } : {}),
            },
          }
        : {}),
      interactions: interactions.map((row) => ({
        id: row.id,
        runID: row.run_id,
        kind: row.kind,
        prompt: row.prompt,
        status: row.status,
        ...(row.outcome !== null ? { outcome: row.outcome } : {}),
        ...(row.response_fingerprint !== null ? { responseFingerprint: row.response_fingerprint } : {}),
      })),
      work: work.map((row) => ({
        id: row.id,
        runID: row.run_id,
        ...(row.parent_id !== null ? { parentID: row.parent_id } : {}),
        title: row.title,
        status: row.status,
      })),
      transcript: transcript.map((row) => ({
        runID: row.run_id,
        ordinal: row.ordinal,
        kind: row.kind,
        text: row.text,
      })),
    } satisfies Snapshot
  })
}

/**
 * Launch evidence is carried by the immutable admission fact rather than a
 * mutable process row. That keeps it in the same ordered durable history as
 * its launch generation and preserves older rows that predate evidence.
 */
function launchEvidence(db: Database.Interface["db"], sessionID: SessionID, launchID: Harness.LaunchID) {
  const decode = Schema.decodeUnknownOption(Harness.Event.Launch.Admitted.data)
  return db
    .select({ data: HarnessLogTable.data })
    .from(HarnessLogTable)
    .where(and(eq(HarnessLogTable.session_id, sessionID), eq(HarnessLogTable.type, Harness.Event.Launch.Admitted.type)))
    .orderBy(asc(HarnessLogTable.seq))
    .all()
    .pipe(
      Effect.orDie,
      Effect.map(
        (rows) =>
          rows.map((row) => Option.getOrUndefined(decode(row.data))).find((event) => event?.launchID === launchID)
            ?.evidence,
      ),
    )
}

export const node = makeGlobalNode({ service: Service, layer, deps: [Database.node] })
