import { describe, expect } from "bun:test"
import { Effect } from "effect"
import { asc, eq, sql } from "drizzle-orm"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { HarnessStore } from "@supercode/core/harness/store"
import {
  HarnessLaunchTable,
  HarnessLogTable,
  HarnessRunTable,
  HarnessSessionTable,
  HarnessSnapshotTable,
} from "@supercode/core/harness/sql"
import { ProjectTable } from "@supercode/core/project/sql"
import { Event } from "@supercode/schema/event"
import { Harness } from "@supercode/schema/harness"
import { Project } from "@supercode/schema/project"
import { AbsolutePath } from "@supercode/schema/schema"
import { SessionID } from "@supercode/schema/session-id"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { testEffect } from "./lib/effect"

const it = testEffect(AppNodeBuilder.build(LayerNode.group([Database.node, HarnessStore.node])))

const sessionID = SessionID.make("ses_harness_store")

const prepare = Effect.fn("HarnessStoreTest.prepare")(function* () {
  const db = (yield* Database.Service).db
  yield* db
    .insert(ProjectTable)
    .values({ id: Project.ID.global, worktree: AbsolutePath.make("/project"), sandboxes: [] })
    .run()
  yield* db.run(sql`
    INSERT INTO session_v2 (id, project_id, slug, directory, version, time_created, time_updated)
    VALUES (${sessionID}, ${Project.ID.global}, 'harness-store', '/project', 'test', 0, 0)
  `)
  return db
})

describe("HarnessStore", () => {
  it.effect("reads the immutable provider binding and its private durable log by cursor", () =>
    Effect.gen(function* () {
      const db = yield* prepare()
      const store = yield* HarnessStore.Service

      yield* db
        .insert(HarnessSessionTable)
        .values({ session_id: sessionID, provider: "codex", time_created: 0, time_updated: 0 })
        .run()
      expect(yield* store.binding(sessionID)).toEqual({ sessionID, provider: "codex" })

      yield* db
        .insert(HarnessLogTable)
        .values([
          {
            session_id: sessionID,
            seq: 0,
            event_id: Event.ID.make("evt_harness_zero"),
            type: Harness.Event.Bound.type,
            data: { sessionID, provider: "codex" },
            time_created: 10,
          },
          {
            session_id: sessionID,
            seq: 1,
            event_id: Event.ID.make("evt_harness_one"),
            type: Harness.Event.Launch.Admitted.type,
            data: { sessionID, launchID: "hlaunch_store", provider: "codex" },
            time_created: 20,
          },
        ])
        .run()
      yield* db
        .insert(HarnessSnapshotTable)
        .values({
          session_id: sessionID,
          watermark: 1,
          lifecycle: "ready",
          freshness: "fresh",
          conversation_id: null,
          launch_id: null,
          run_id: null,
          recovery_reason: null,
          time_updated: 20,
        })
        .run()

      const launchID = Harness.LaunchID.make("hlaunch_store_run")
      const runID = Harness.RunID.make("hrun_store_run")
      yield* db
        .insert(HarnessLaunchTable)
        .values({
          id: launchID,
          session_id: sessionID,
          provider: "codex",
          status: "ended",
          reason: null,
          exit_code: 0,
          time_admitted: 20,
          time_ended: 20,
        })
        .run()
      yield* db
        .insert(HarnessRunTable)
        .values({
          id: runID,
          session_id: sessionID,
          launch_id: launchID,
          text: "durably admitted input",
          dispatch: "acknowledged",
          status: "succeeded",
          reason: null,
          time_admitted: 20,
          time_updated: 20,
        })
        .run()

      expect((yield* store.log({ sessionID })).map((entry) => entry.seq)).toEqual([0, 1])
      expect(yield* store.run(runID)).toEqual({
        sessionID,
        run: {
          id: runID,
          launchID,
          text: "durably admitted input",
          dispatch: "acknowledged",
          status: "succeeded",
        },
      })
      expect(yield* store.run(Harness.RunID.make("hrun_store_missing"))).toBeUndefined()
      expect((yield* store.log({ sessionID, after: 0 })).map((entry) => entry.seq)).toEqual([1])
      expect(yield* store.log({ sessionID, after: 1 })).toEqual([])
      expect(yield* store.current(sessionID)).toMatchObject({
        sessionID,
        provider: "codex",
        cursor: { sessionID, watermark: 1 },
      })
      expect(yield* store.replay({ sessionID, after: { sessionID, watermark: 0 } })).toMatchObject({
        log: [{ seq: 1, event: { type: Harness.Event.Launch.Admitted.type } }],
        expired: false,
      })
      expect(yield* store.replay({ sessionID, after: { sessionID, watermark: 2 } })).toMatchObject({
        log: [],
        expired: true,
      })
      expect(yield* store.read({ sessionID, after: { sessionID, watermark: 0 } })).toMatchObject({
        snapshot: { sessionID, provider: "codex", cursor: { sessionID, watermark: 1 } },
        log: [{ seq: 1, event: { type: Harness.Event.Launch.Admitted.type } }],
        expired: false,
      })
      expect(yield* store.read({ sessionID, after: { sessionID, watermark: 2 } })).toMatchObject({
        snapshot: { sessionID, provider: "codex", cursor: { sessionID, watermark: 1 } },
        log: [],
        expired: true,
      })
      expect(
        (yield* db
          .select()
          .from(HarnessSessionTable)
          .where(eq(HarnessSessionTable.session_id, sessionID))
          .orderBy(asc(HarnessSessionTable.session_id))
          .all()).map((row) => row.provider),
      ).toEqual(["codex"])
    }),
  )
})
