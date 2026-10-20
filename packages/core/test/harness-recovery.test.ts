import { describe, expect } from "bun:test"
import { Effect } from "effect"
import { and, eq, sql } from "drizzle-orm"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { HarnessProjector } from "@supercode/core/harness/projector"
import { HarnessRecovery } from "@supercode/core/harness/recovery"
import { HarnessLaunchTable } from "@supercode/core/harness/sql"
import { HarnessStore } from "@supercode/core/harness/store"
import { ProjectTable } from "@supercode/core/project/sql"
import { Harness } from "@supercode/schema/harness"
import { Project } from "@supercode/schema/project"
import { AbsolutePath } from "@supercode/schema/schema"
import { SessionID } from "@supercode/schema/session-id"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { testEffect } from "./lib/effect"

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([Database.node, Bus.node, HarnessProjector.node, HarnessStore.node, HarnessRecovery.node]),
    [Bus.node.replace(Bus.configured({ persist: false }))],
  ),
)

const activeSessionID = SessionID.make("ses_harness_recovery_active")
const endedSessionID = SessionID.make("ses_harness_recovery_ended")
const activeLaunchID = Harness.LaunchID.make("hlaunch_recovery_active")
const endedLaunchID = Harness.LaunchID.make("hlaunch_recovery_ended")
const activeRunID = Harness.RunID.make("hrun_recovery_active")
const endedRunID = Harness.RunID.make("hrun_recovery_ended")
const activeInteractionID = Harness.InteractionID.make("hint_recovery_active")
const endedInteractionID = Harness.InteractionID.make("hint_recovery_ended")

const prepare = Effect.fn("HarnessRecoveryTest.prepare")(function* () {
  const db = (yield* Database.Service).db
  yield* db
    .insert(ProjectTable)
    .values({ id: Project.ID.global, worktree: AbsolutePath.make("/project"), sandboxes: [] })
    .run()
  yield* db.run(sql`
    INSERT INTO session_v2 (id, project_id, slug, directory, version, time_created, time_updated)
    VALUES (${activeSessionID}, ${Project.ID.global}, 'harness-recovery-active', '/project', 'test', 0, 0),
           (${endedSessionID}, ${Project.ID.global}, 'harness-recovery-ended', '/project', 'test', 0, 0)
  `)
})

describe("HarnessRecovery", () => {
  it.effect("marks unfinished launches recovery-required without changing terminal launches", () =>
    Effect.gen(function* () {
      yield* prepare()
      const bus = yield* Bus.Service
      const store = yield* HarnessStore.Service
      const recovery = yield* HarnessRecovery.Service

      yield* bus.publish(Harness.Event.Bound, { sessionID: activeSessionID, provider: "codex" })
      yield* bus.publish(Harness.Event.Launch.Admitted, {
        sessionID: activeSessionID,
        launchID: activeLaunchID,
        provider: "codex",
      })
      yield* bus.publish(Harness.Event.Run.Admitted, {
        sessionID: activeSessionID,
        launchID: activeLaunchID,
        runID: activeRunID,
        text: "Wait for a server-owned approval",
      })
      yield* bus.publish(Harness.Event.Interaction.Requested, {
        sessionID: activeSessionID,
        interaction: {
          id: activeInteractionID,
          runID: activeRunID,
          kind: "approval",
          prompt: "Approve the active launch?",
        },
      })
      yield* bus.publish(Harness.Event.Bound, { sessionID: endedSessionID, provider: "claude" })
      yield* bus.publish(Harness.Event.Launch.Admitted, {
        sessionID: endedSessionID,
        launchID: endedLaunchID,
        provider: "claude",
      })
      yield* bus.publish(Harness.Event.Run.Admitted, {
        sessionID: endedSessionID,
        launchID: endedLaunchID,
        runID: endedRunID,
        text: "Do not leave a terminal interaction pending",
      })
      yield* bus.publish(Harness.Event.Interaction.Requested, {
        sessionID: endedSessionID,
        interaction: {
          id: endedInteractionID,
          runID: endedRunID,
          kind: "approval",
          prompt: "Approve the already-terminal launch?",
        },
      })
      yield* bus.publish(Harness.Event.Run.Terminalized, {
        sessionID: endedSessionID,
        runID: endedRunID,
        status: "succeeded",
      })
      yield* bus.publish(Harness.Event.Launch.Ended, {
        sessionID: endedSessionID,
        launchID: endedLaunchID,
        reason: "exited",
        exitCode: 0,
      })

      yield* recovery.sweep

      expect(yield* store.get(activeSessionID)).toMatchObject({
        lifecycle: "recovery-required",
        recoveryReason: "Server restarted before the harness launch reached a terminal state.",
        launch: {
          id: activeLaunchID,
          status: "recovery-required",
          reason: "Server restarted before the harness launch reached a terminal state.",
        },
        interactions: [{ id: activeInteractionID, status: "cancelled" }],
      })
      expect(yield* store.get(endedSessionID)).toMatchObject({
        lifecycle: "settled",
        launch: { id: endedLaunchID, status: "ended", reason: "exited", exitCode: 0 },
        interactions: [{ id: endedInteractionID, status: "cancelled" }],
      })
      expect((yield* store.log({ sessionID: activeSessionID })).map((entry) => entry.event.type)).toEqual([
        Harness.Event.Bound.type,
        Harness.Event.Launch.Admitted.type,
        Harness.Event.Run.Admitted.type,
        Harness.Event.Interaction.Requested.type,
        Harness.Event.Interaction.Cancelled.type,
        Harness.Event.Launch.RecoveryRequired.type,
      ])
      expect((yield* store.log({ sessionID: endedSessionID })).map((entry) => entry.event.type)).toEqual([
        Harness.Event.Bound.type,
        Harness.Event.Launch.Admitted.type,
        Harness.Event.Run.Admitted.type,
        Harness.Event.Interaction.Requested.type,
        Harness.Event.Run.Terminalized.type,
        Harness.Event.Launch.Ended.type,
        Harness.Event.Interaction.Cancelled.type,
      ])
      expect((yield* store.log({ sessionID: endedSessionID })).map((entry) => entry.event.type)).not.toContain(
        Harness.Event.Launch.RecoveryRequired.type,
      )
    }),
  )

  it.effect("is idempotent after the projector records recovery", () =>
    Effect.gen(function* () {
      yield* prepare()
      const bus = yield* Bus.Service
      const db = (yield* Database.Service).db
      const store = yield* HarnessStore.Service
      const recovery = yield* HarnessRecovery.Service

      yield* bus.publish(Harness.Event.Bound, { sessionID: activeSessionID, provider: "codex" })
      yield* bus.publish(Harness.Event.Launch.Admitted, {
        sessionID: activeSessionID,
        launchID: activeLaunchID,
        provider: "codex",
      })

      yield* recovery.sweep
      yield* recovery.sweep

      expect(
        (yield* store.log({ sessionID: activeSessionID })).filter(
          (entry) => entry.event.type === Harness.Event.Launch.RecoveryRequired.type,
        ),
      ).toHaveLength(1)
      expect(
        yield* db
          .select({ status: HarnessLaunchTable.status })
          .from(HarnessLaunchTable)
          .where(and(eq(HarnessLaunchTable.session_id, activeSessionID), eq(HarnessLaunchTable.id, activeLaunchID)))
          .get(),
      ).toEqual({ status: "recovery-required" })
    }),
  )
})
