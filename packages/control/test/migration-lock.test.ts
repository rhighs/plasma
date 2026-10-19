import { Database } from "@supercode/control/db"
import { migrations } from "@supercode/control/migrations"
import { SQL } from "bun"
import { describe, expect, test } from "bun:test"
import { Effect } from "effect"

/**
 * Migrations under the conditions a deployment creates.
 *
 * During a rollout two containers can start at the same instant, and after a
 * rollback an older image can meet a schema a newer release migrated. Neither
 * is visible on the shared test database, which is already migrated: these
 * tests therefore run against a scratch database created and dropped per test.
 */
const databaseUrl = process.env.CONTROL_TEST_DATABASE_URL

const requiredUrl = () => {
  if (databaseUrl === undefined) throw new Error("CONTROL_TEST_DATABASE_URL is required")
  return databaseUrl
}

/**
 * A scratch database this test owns completely, so the first migration ever
 * applied to it is the one under test.
 */
const scratchDatabase = async () => {
  const name = `control_migration_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 8)}`
  const url = new URL(requiredUrl())
  const admin = new SQL(url.toString())
  await admin.unsafe(`CREATE DATABASE "${name}"`)
  url.pathname = `/${name}`
  return {
    url: url.toString(),
    drop: async () => {
      await admin.unsafe(`DROP DATABASE IF EXISTS "${name}" WITH (FORCE)`)
      await admin.close()
    },
  }
}

const withScratchDatabase = async (use: (url: string) => Promise<void>) => {
  const scratch = await scratchDatabase()
  try {
    await use(scratch.url)
  } finally {
    await scratch.drop()
  }
}

/** Runs `use` inside one Database service whose pool closes when it returns. */
const withDatabase = <A>(url: string, use: (db: Database.Interface) => Effect.Effect<A, unknown>) =>
  Effect.runPromise(
    Effect.gen(function* () {
      const db = yield* Database.make(url)
      return yield* use(db)
    }).pipe(Effect.scoped),
  )

describe.skipIf(databaseUrl === undefined)("control-plane migrations", () => {
  test("two containers starting at once apply every migration exactly once", async () => {
    await withScratchDatabase(async (url) => {
      // Two independent pools, exactly as two containers would be.
      const [first, second] = await Effect.runPromise(
        Effect.gen(function* () {
          const left = yield* Database.make(url)
          const right = yield* Database.make(url)
          return yield* Effect.all([left.migrate, right.migrate], { concurrency: "unbounded" })
        }).pipe(Effect.scoped),
      )

      // The advisory lock serializes the two transactions: the loser waits,
      // then finds the journal current and applies nothing. Without the lock
      // the two would race on the same CREATE TABLE.
      const applied = [...first.applied, ...second.applied]
      expect(new Set(applied).size).toBe(applied.length)
      expect([...applied].sort()).toEqual(migrations.map((migration) => migration.id).sort())

      const probe = await withDatabase(url, (db) => db.probe)
      expect(probe.connected).toBe(true)
      expect(probe.current).toBe(true)
      expect(probe.schemaVersion).toBe(migrations.length)
    })
  })

  test("a database migrated by a newer release refuses to run this image", async () => {
    await withScratchDatabase(async (url) => {
      await withDatabase(url, (db) =>
        Effect.gen(function* () {
          yield* db.migrate

          // A release newer than this image writes a migration this image has
          // never heard of; the journal is the only place that fact lives.
          yield* Effect.promise(() =>
            db.sql.unsafe(`INSERT INTO control_migration (id, checksum, applied_at) VALUES ($1, $2, $3)`, [
              "9999_from_a_newer_release",
              "a-checksum-this-image-cannot-verify",
              Date.now(),
            ]),
          )

          const refused = yield* db.migrate.pipe(Effect.flip)
          expect(refused.message).toContain("9999_from_a_newer_release")

          // The guard is what fails; readiness still reports the state honestly
          // rather than claiming a schema this image cannot serve.
          const probe = yield* db.probe
          expect(probe.connected).toBe(true)
          expect(probe.current).toBe(false)
        }),
      )
    })
  })

  test("a journal that is not a prefix is refused before any SQL runs", async () => {
    await withScratchDatabase(async (url) => {
      await withDatabase(url, (db) =>
        Effect.gen(function* () {
          yield* db.migrate
          const ids = migrations.map((migration) => migration.id).sort()
          const gap = ids[ids.length - 2]
          yield* Effect.promise(() => db.sql.unsafe(`DELETE FROM control_migration WHERE id = $1`, [gap]))

          const refused = yield* db.migrate.pipe(Effect.flip)
          expect(refused.message).toContain("not a prefix")
          expect(refused.message).toContain(gap)

          const rows = yield* Effect.promise(() => db.sql.unsafe(`SELECT id FROM control_migration`))
          expect(rows.length).toBe(ids.length - 1)
        }),
      )
    })
  })

  test("a fresh database reads as reachable and pending, not unreachable", async () => {
    await withScratchDatabase(async (url) => {
      await withDatabase(url, (db) =>
        Effect.gen(function* () {
          const before = yield* db.probe
          expect(before.connected).toBe(true)
          expect(before.current).toBe(false)
          expect(before.schemaVersion).toBe(0)

          yield* db.migrate

          const after = yield* db.probe
          expect(after.connected).toBe(true)
          expect(after.current).toBe(true)
        }),
      )
    })
  })
})
