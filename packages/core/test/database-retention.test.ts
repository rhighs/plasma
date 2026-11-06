import { expect, test } from "bun:test"
import path from "node:path"
import { sql } from "drizzle-orm"
import { Effect, Layer } from "effect"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Database } from "@plasma/core/database/database"
import { DatabaseRetention } from "@plasma/core/database/retention"
import { FSUtil } from "@plasma/util/fs-util"
import { Global } from "@plasma/util/global"
import { tmpdir } from "./fixture/tmpdir"

const DAY = 24 * 60 * 60 * 1000
const NOW = Date.UTC(2026, 9, 30)
const MIB = 1024 * 1024

type DB = Database.Interface["db"]

const run = (db: DB, id: string, status: string, created: number, completed: number | null) =>
  db.run(sql`
    INSERT INTO workflow_run (id, session_id, workflow, source, status, time_created, time_updated, time_completed)
    VALUES (${id}, 's', 'w', 'builtin', ${status}, ${created}, ${created}, ${completed})
  `)

const step = (db: DB, runID: string, id: string) =>
  db.run(sql`
    INSERT INTO workflow_step (run_id, id, kind, title, state, attempt, fingerprint, time_created, time_updated)
    VALUES (${runID}, ${id}, 'task', 't', 'completed', 1, 'f', ${NOW}, ${NOW})
  `)

const withDatabase = <A, E>(file: string, body: Effect.Effect<A, E, Database.Service>, data: string) =>
  Effect.runPromise(
    body.pipe(
      Effect.orDie,
      Effect.provide(Layer.fresh(Database.layer({ path: file }))),
      Effect.provideService(Global.Service, Global.make({ data })),
      Effect.scoped,
    ),
  )

const rows = <A>(values: ReadonlyArray<unknown>) => values as A[]

test("deletes finished runs older than the window and their steps, keeping unfinished runs", async () => {
  await using tmp = await tmpdir()
  const result = await withDatabase(
    path.join(tmp.path, "retention.sqlite"),
    Effect.gen(function* () {
      const { db } = yield* Database.Service
      // Fixtures skip the project and session rows the runtime always has.
      yield* db.run(sql`PRAGMA foreign_keys = OFF`)
      yield* run(db, "old", "completed", NOW - 40 * DAY, NOW - 40 * DAY)
      yield* step(db, "old", "s1")
      yield* step(db, "old", "s2")
      yield* run(db, "failed", "failed", NOW - 39 * DAY, NOW - 39 * DAY)
      yield* step(db, "failed", "s1")
      yield* run(db, "cancelled", "cancelled", NOW - 39 * DAY, NOW - 39 * DAY)
      yield* step(db, "cancelled", "s1")
      yield* run(db, "active", "running", NOW - 38 * DAY, null)
      yield* step(db, "active", "s1")
      yield* run(db, "waiting", "waiting", NOW - 37 * DAY, null)
      yield* step(db, "waiting", "s1")
      yield* run(db, "paused", "paused", NOW - 36 * DAY, null)
      yield* step(db, "paused", "s1")
      yield* run(db, "queued", "queued", NOW - 36 * DAY, null)
      yield* step(db, "queued", "s1")
      yield* run(db, "recent", "completed", NOW - DAY, NOW - DAY)
      yield* step(db, "recent", "s1")

      // Left off from the fixtures: prune must turn enforcement on before it deletes the runs.
      const deleted = yield* DatabaseRetention.prune(db, { days: 30, keepRecent: 0, now: NOW })
      yield* DatabaseRetention.compact(db)
      return {
        deleted,
        runs: rows<{ id: string }>(yield* db.all(sql`SELECT id FROM workflow_run ORDER BY id`)).map((row) => row.id),
        steps: rows<{ run_id: string }>(yield* db.all(sql`SELECT run_id FROM workflow_step ORDER BY run_id, id`)).map(
          (row) => row.run_id,
        ),
      }
    }),
    tmp.path,
  )

  expect(result.deleted).toBe(3)
  expect(result.runs).toEqual(["active", "paused", "queued", "recent", "waiting"])
  expect(result.steps).toEqual(["active", "paused", "queued", "recent", "waiting"])
})

test("keeps a finished run inside the window", async () => {
  await using tmp = await tmpdir()
  const result = await withDatabase(
    path.join(tmp.path, "window.sqlite"),
    Effect.gen(function* () {
      const { db } = yield* Database.Service
      yield* db.run(sql`PRAGMA foreign_keys = OFF`)
      yield* run(db, "old", "completed", NOW - 40 * DAY, NOW - 40 * DAY)
      yield* run(db, "recent", "completed", NOW - 2 * DAY, NOW - 2 * DAY)
      yield* db.run(sql`PRAGMA foreign_keys = ON`)

      yield* DatabaseRetention.prune(db, { days: 30, keepRecent: 0, now: NOW })
      return rows<{ id: string }>(yield* db.all(sql`SELECT id FROM workflow_run ORDER BY id`)).map((row) => row.id)
    }),
    tmp.path,
  )

  expect(result).toEqual(["recent"])
})

test("keeps the most recent runs even when older than the window", async () => {
  await using tmp = await tmpdir()
  const result = await withDatabase(
    path.join(tmp.path, "recent.sqlite"),
    Effect.gen(function* () {
      const { db } = yield* Database.Service
      yield* db.run(sql`PRAGMA foreign_keys = OFF`)
      yield* run(db, "older", "completed", NOW - 60 * DAY, NOW - 60 * DAY)
      yield* run(db, "newer", "completed", NOW - 50 * DAY, NOW - 50 * DAY)
      yield* db.run(sql`PRAGMA foreign_keys = ON`)

      yield* DatabaseRetention.prune(db, { days: 30, keepRecent: 1, now: NOW })
      return rows<{ id: string }>(yield* db.all(sql`SELECT id FROM workflow_run ORDER BY id`)).map((row) => row.id)
    }),
    tmp.path,
  )

  expect(result).toEqual(["newer"])
})

test("reports the database size above the threshold and not below", async () => {
  await using tmp = await tmpdir()
  const file = path.join(tmp.path, "size.sqlite")
  const report = await Effect.runPromise(
    Effect.gen(function* () {
      const fs = yield* FSUtil.Service
      yield* fs.writeFile(file, new Uint8Array(2 * MIB))
      const measured = yield* DatabaseRetention.measure(fs, file)
      const below = DatabaseRetention.warning(file, measured.bytes, {
        retentionDays: 30,
        keepRecentRuns: 50,
        sizeWarningBytes: 3 * MIB,
      })
      const above = DatabaseRetention.warning(file, measured.bytes, {
        retentionDays: 30,
        keepRecentRuns: 50,
        sizeWarningBytes: 1 * MIB,
      })
      return { measured, below, above }
    }).pipe(Effect.provide(LayerNode.compile(FSUtil.node))),
  )

  expect(report.measured.bytes).toBe(2 * MIB)
  expect(report.below).toBeUndefined()
  expect(report.above).toContain(file)
  expect(report.above).toContain("2.0 MiB")
  expect(report.above).toContain("1.0 MiB")
  expect(report.above).toContain("30 days")
})
