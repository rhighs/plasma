import { describe, expect } from "bun:test"
import { Effect, Exit } from "effect"
import { asc, eq, sql } from "drizzle-orm"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { HarnessProjector } from "@supercode/core/harness/projector"
import { HarnessStore } from "@supercode/core/harness/store"
import { HarnessLogTable, HarnessRunTable } from "@supercode/core/harness/sql"
import { EventTable } from "@supercode/core/event/sql"
import { Event } from "@supercode/schema/event"
import { ProjectTable } from "@supercode/core/project/sql"
import { Harness } from "@supercode/schema/harness"
import { Project } from "@supercode/schema/project"
import { AbsolutePath, NonNegativeInt } from "@supercode/schema/schema"
import { SessionID } from "@supercode/schema/session-id"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { testEffect } from "./lib/effect"

const it = testEffect(
  AppNodeBuilder.build(LayerNode.group([Database.node, Bus.node, HarnessProjector.node, HarnessStore.node]), [
    Bus.node.replace(Bus.configured({ persist: false })),
  ]),
)

const sessionID = SessionID.make("ses_harness_projector")
const launchID = Harness.LaunchID.make("hlaunch_projector")
const runID = Harness.RunID.make("hrun_projector")
const interactionID = Harness.InteractionID.make("hint_projector")
const workID = Harness.WorkID.make("hwork_projector")
const responseFingerprint = Harness.InteractionResponseFingerprint.make("a".repeat(64))

const prepare = Effect.fn("HarnessProjectorTest.prepare")(function* () {
  const db = (yield* Database.Service).db
  yield* db
    .insert(ProjectTable)
    .values({ id: Project.ID.global, worktree: AbsolutePath.make("/project"), sandboxes: [] })
    .run()
  yield* db.run(sql`
    INSERT INTO session_v2 (id, project_id, slug, directory, version, time_created, time_updated)
    VALUES (${sessionID}, ${Project.ID.global}, 'harness-projector', '/project', 'test', 0, 0)
  `)
})

describe("HarnessProjector", () => {
  it.effect("projects the harness read model and its own durable replay log without EventTable", () =>
    Effect.gen(function* () {
      yield* prepare()
      const bus = yield* Bus.Service
      const store = yield* HarnessStore.Service
      const evidence = Harness.LaunchEvidence.make({
        configuration: {
          executable: "configured",
          profile: "configured",
          environment: "minimal-allowlist",
        },
        protocol: "codex-app-server",
        version: "1.2.3",
        authentication: "not-preflighted",
        capabilities: ["conversation-resume", "interaction-response", "steer", "worker-observation"],
      })

      yield* bus.publish(Harness.Event.Bound, { sessionID, provider: "codex" })
      yield* bus.publish(Harness.Event.Conversation.Identified, {
        sessionID,
        conversation: { id: Harness.ConversationID.make("hconv_projector"), provider: "codex" },
      })
      yield* bus.publish(Harness.Event.Launch.Admitted, { sessionID, launchID, provider: "codex", evidence })
      yield* bus.publish(Harness.Event.Run.Admitted, {
        sessionID,
        launchID,
        runID,
        text: "Build the server-owned harness",
      })
      yield* bus.publish(Harness.Event.Run.DispatchIntended, { sessionID, launchID, runID })
      yield* bus.publish(Harness.Event.Run.DispatchAcknowledged, { sessionID, launchID, runID })
      yield* bus.publish(Harness.Event.Transcript.Appended, {
        sessionID,
        transcript: { runID, ordinal: NonNegativeInt.make(0), kind: "output", text: "Working" },
      })
      yield* bus.publish(Harness.Event.Interaction.Requested, {
        sessionID,
        interaction: { id: interactionID, runID, kind: "approval", prompt: "Approve file access?" },
      })
      yield* bus.publish(Harness.Event.Interaction.Settled, {
        sessionID,
        interactionID,
        outcome: "accepted",
        responseFingerprint,
      })
      yield* bus.publish(Harness.Event.Work.Observed, {
        sessionID,
        work: { id: workID, runID, title: "Implement persistence", status: "running" },
      })
      yield* bus.publish(Harness.Event.Work.Settled, { sessionID, workID, status: "settled" })
      yield* bus.publish(Harness.Event.Run.Terminalized, { sessionID, runID, status: "succeeded" })
      yield* bus.publish(Harness.Event.Launch.Ended, { sessionID, launchID, reason: "exited", exitCode: 0 })

      expect(yield* store.get(sessionID)).toMatchObject({
        sessionID,
        provider: "codex",
        lifecycle: "settled",
        freshness: "fresh",
        cursor: { sessionID, watermark: 12 },
        conversation: { id: Harness.ConversationID.make("hconv_projector"), provider: "codex" },
        launch: { id: launchID, provider: "codex", status: "ended", reason: "exited", exitCode: 0, evidence },
        run: {
          id: runID,
          launchID,
          text: "Build the server-owned harness",
          dispatch: "acknowledged",
          status: "succeeded",
        },
        interactions: [
          {
            id: interactionID,
            runID,
            kind: "approval",
            prompt: "Approve file access?",
            status: "settled",
            outcome: "accepted",
            responseFingerprint,
          },
        ],
        work: [{ id: workID, runID, title: "Implement persistence", status: "settled" }],
        transcript: [{ runID, ordinal: 0, kind: "output", text: "Working" }],
      })
      expect((yield* store.log({ sessionID })).map((entry) => entry.seq)).toEqual([...Array(13).keys()])
      expect((yield* store.log({ sessionID }))[8]?.event).toEqual({
        type: Harness.Event.Interaction.Settled.type,
        data: { sessionID, interactionID, outcome: "accepted" },
      })
      expect(JSON.stringify(yield* store.get(sessionID))).not.toContain("/server/private")
      const db = (yield* Database.Service).db
      expect(
        (yield* db.select().from(HarnessLogTable).orderBy(asc(HarnessLogTable.seq)).all()).map((entry) => entry.type),
      ).toEqual([
        Harness.Event.Bound.type,
        Harness.Event.Conversation.Identified.type,
        Harness.Event.Launch.Admitted.type,
        Harness.Event.Run.Admitted.type,
        Harness.Event.Run.DispatchIntended.type,
        Harness.Event.Run.DispatchAcknowledged.type,
        Harness.Event.Transcript.Appended.type,
        Harness.Event.Interaction.Requested.type,
        Harness.Event.Interaction.Settled.type,
        Harness.Event.Work.Observed.type,
        Harness.Event.Work.Settled.type,
        Harness.Event.Run.Terminalized.type,
        Harness.Event.Launch.Ended.type,
      ])
      expect(yield* db.select().from(EventTable).all()).toEqual([])
    }),
  )

  it.effect("rejects events that try to change the bound provider", () =>
    Effect.gen(function* () {
      yield* prepare()
      const bus = yield* Bus.Service
      const store = yield* HarnessStore.Service
      yield* bus.publish(Harness.Event.Bound, { sessionID, provider: "codex" })

      const rejected = yield* Effect.exit(
        bus.publish(Harness.Event.Launch.Admitted, {
          sessionID,
          launchID: Harness.LaunchID.make("hlaunch_wrong_provider"),
          provider: "claude",
        }),
      )

      expect(Exit.isFailure(rejected)).toBe(true)
      expect((yield* store.log({ sessionID })).map((entry) => entry.event.type)).toEqual([Harness.Event.Bound.type])
      expect(yield* store.get(sessionID)).toMatchObject({ provider: "codex", lifecycle: "ready" })
    }),
  )

  it.effect("treats a run id admitted by another Session as an invariant violation", () =>
    Effect.gen(function* () {
      yield* prepare()
      const otherSessionID = SessionID.make("ses_harness_projector_other")
      const otherLaunchID = Harness.LaunchID.make("hlaunch_projector_other")
      const db = (yield* Database.Service).db
      yield* db.run(sql`
        INSERT INTO session_v2 (id, project_id, slug, directory, version, time_created, time_updated)
        VALUES (${otherSessionID}, ${Project.ID.global}, 'harness-projector-other', '/project', 'test', 0, 0)
      `)
      const bus = yield* Bus.Service

      yield* bus.publish(Harness.Event.Bound, { sessionID, provider: "codex" })
      yield* bus.publish(Harness.Event.Launch.Admitted, { sessionID, launchID, provider: "codex" })
      yield* bus.publish(Harness.Event.Run.Admitted, {
        sessionID,
        launchID,
        runID,
        text: "First durable owner",
      })
      yield* bus.publish(Harness.Event.Bound, { sessionID: otherSessionID, provider: "codex" })
      yield* bus.publish(Harness.Event.Launch.Admitted, {
        sessionID: otherSessionID,
        launchID: otherLaunchID,
        provider: "codex",
      })

      expect(
        Exit.isFailure(
          yield* Effect.exit(
            bus.publish(Harness.Event.Run.Admitted, {
              sessionID: otherSessionID,
              launchID: otherLaunchID,
              runID,
              text: "A conflicting durable owner",
            }),
          ),
        ),
      ).toBeTrue()
      expect(
        yield* db
          .select({ sessionID: HarnessRunTable.session_id })
          .from(HarnessRunTable)
          .where(eq(HarnessRunTable.id, runID))
          .get()
          .pipe(Effect.orDie),
      ).toEqual({ sessionID })
    }),
  )

  it.effect("keeps dispatch uncertainty visible until an explicit new launch clears it", () =>
    Effect.gen(function* () {
      yield* prepare()
      const bus = yield* Bus.Service
      const store = yield* HarnessStore.Service
      const uncertainLaunchID = Harness.LaunchID.make("hlaunch_uncertain")
      const uncertainRunID = Harness.RunID.make("hrun_uncertain")
      const recoveredLaunchID = Harness.LaunchID.make("hlaunch_recovered")
      yield* bus.publish(Harness.Event.Bound, { sessionID, provider: "codex" })
      yield* bus.publish(Harness.Event.Launch.Admitted, {
        sessionID,
        launchID: uncertainLaunchID,
        provider: "codex",
      })
      yield* bus.publish(Harness.Event.Run.Admitted, {
        sessionID,
        launchID: uncertainLaunchID,
        runID: uncertainRunID,
        text: "Do not replay this provider input automatically",
      })
      yield* bus.publish(Harness.Event.Run.DispatchIndeterminate, {
        sessionID,
        launchID: uncertainLaunchID,
        runID: uncertainRunID,
        reason: "Process exited before acknowledgement",
      })

      expect(yield* store.get(sessionID)).toMatchObject({
        lifecycle: "recovery-required",
        recoveryReason: "Process exited before acknowledgement",
        run: { id: uncertainRunID, dispatch: "indeterminate" },
      })

      yield* bus.publish(Harness.Event.Launch.Admitted, {
        sessionID,
        launchID: recoveredLaunchID,
        provider: "codex",
      })

      expect(yield* store.get(sessionID)).toMatchObject({
        lifecycle: "launching",
        launch: { id: recoveredLaunchID, status: "active" },
      })
      expect((yield* store.get(sessionID))?.recoveryReason).toBeUndefined()
    }),
  )

  it.effect("suppresses a late provider cancellation after a user settlement", () =>
    Effect.gen(function* () {
      yield* prepare()
      const bus = yield* Bus.Service
      const store = yield* HarnessStore.Service
      yield* bus.publish(Harness.Event.Bound, { sessionID, provider: "codex" })
      yield* bus.publish(Harness.Event.Launch.Admitted, { sessionID, launchID, provider: "codex" })
      yield* bus.publish(Harness.Event.Run.Admitted, {
        sessionID,
        launchID,
        runID,
        text: "Wait for an interaction before continuing",
      })
      yield* bus.publish(Harness.Event.Interaction.Requested, {
        sessionID,
        interaction: { id: interactionID, runID, kind: "approval", prompt: "Approve this operation?" },
      })
      yield* bus.publish(Harness.Event.Interaction.Settled, {
        sessionID,
        interactionID,
        outcome: "accepted",
        responseFingerprint,
      })
      yield* bus.publish(Harness.Event.Interaction.Cancelled, { sessionID, interactionID })

      expect(yield* store.get(sessionID)).toMatchObject({
        lifecycle: "running",
        cursor: { sessionID, watermark: 4 },
        interactions: [
          {
            id: interactionID,
            status: "settled",
            outcome: "accepted",
            responseFingerprint,
          },
        ],
      })
      expect((yield* store.log({ sessionID })).map((entry) => entry.event.type)).toEqual([
        Harness.Event.Bound.type,
        Harness.Event.Launch.Admitted.type,
        Harness.Event.Run.Admitted.type,
        Harness.Event.Interaction.Requested.type,
        Harness.Event.Interaction.Settled.type,
      ])
      expect(yield* store.log({ sessionID, after: 4 })).toEqual([])
    }),
  )

  it.effect("suppresses a late user settlement after provider cancellation", () =>
    Effect.gen(function* () {
      yield* prepare()
      const bus = yield* Bus.Service
      const store = yield* HarnessStore.Service
      yield* bus.publish(Harness.Event.Bound, { sessionID, provider: "codex" })
      yield* bus.publish(Harness.Event.Launch.Admitted, { sessionID, launchID, provider: "codex" })
      yield* bus.publish(Harness.Event.Run.Admitted, {
        sessionID,
        launchID,
        runID,
        text: "Wait for an interaction before continuing",
      })
      yield* bus.publish(Harness.Event.Interaction.Requested, {
        sessionID,
        interaction: { id: interactionID, runID, kind: "approval", prompt: "Approve this operation?" },
      })
      yield* bus.publish(Harness.Event.Interaction.Cancelled, { sessionID, interactionID })
      yield* bus.publish(Harness.Event.Interaction.Settled, {
        sessionID,
        interactionID,
        outcome: "accepted",
        responseFingerprint,
      })

      expect(yield* store.get(sessionID)).toMatchObject({
        lifecycle: "running",
        cursor: { sessionID, watermark: 4 },
        interactions: [
          {
            id: interactionID,
            status: "cancelled",
          },
        ],
      })
      expect((yield* store.log({ sessionID })).map((entry) => entry.event.type)).toEqual([
        Harness.Event.Bound.type,
        Harness.Event.Launch.Admitted.type,
        Harness.Event.Run.Admitted.type,
        Harness.Event.Interaction.Requested.type,
        Harness.Event.Interaction.Cancelled.type,
      ])
      expect(yield* store.log({ sessionID, after: 4 })).toEqual([])
    }),
  )

  it.effect("replays a pre-fingerprint settlement without retaining its response", () =>
    Effect.gen(function* () {
      yield* prepare()
      const bus = yield* Bus.Service
      const store = yield* HarnessStore.Service
      yield* bus.publish(Harness.Event.Bound, { sessionID, provider: "codex" })
      yield* bus.publish(Harness.Event.Launch.Admitted, { sessionID, launchID, provider: "codex" })
      yield* bus.publish(Harness.Event.Run.Admitted, {
        sessionID,
        launchID,
        runID,
        text: "Wait for a legacy interaction response",
      })
      yield* bus.publish(Harness.Event.Interaction.Requested, {
        sessionID,
        interaction: { id: interactionID, runID, kind: "approval", prompt: "Approve this operation?" },
      })
      yield* bus.replay({
        id: Event.ID.create(),
        created: 1,
        type: Bus.versionedType(Harness.Event.Interaction.SettledV1.type, 1),
        seq: 4,
        aggregateID: sessionID,
        data: { sessionID, interactionID, response: "private legacy response" },
      })

      const snapshot = yield* store.get(sessionID)
      expect(snapshot?.interactions).toEqual([
        {
          id: interactionID,
          runID,
          kind: "approval",
          prompt: "Approve this operation?",
          status: "settled",
        },
      ])
      const log = yield* store.log({ sessionID })
      expect(log.at(-1)?.event).toEqual({
        type: Harness.Event.Interaction.Settled.type,
        data: { sessionID, interactionID },
      })
      expect(JSON.stringify(log)).not.toContain("private legacy response")
    }),
  )
})
