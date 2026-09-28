import { expect, test } from "bun:test"
import fs from "node:fs/promises"
import path from "node:path"
import { sql } from "drizzle-orm"
import { Effect, Layer } from "effect"
import { Database } from "@supercode/core/database/database"
import { Global } from "@supercode/util/global"
import { tmpdir } from "./fixture/tmpdir"

const limit = 8 * 1024 * 1024

test("shrinks the WAL back to its size limit after a write burst", async () => {
  await using tmp = await tmpdir()
  const filename = path.join(tmp.path, "wal.sqlite")

  const sizes = await Effect.runPromise(
    Effect.gen(function* () {
      const db = (yield* Database.Service).db
      yield* db.run(sql`CREATE TABLE burst (data BLOB)`)
      yield* db.run(sql`
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 24)
        INSERT INTO burst SELECT randomblob(1048576) FROM n
      `)
      const burst = yield* Effect.promise(() => fs.stat(`${filename}-wal`))
      yield* db.run(sql`INSERT INTO burst VALUES (x'00')`)
      const after = yield* Effect.promise(() => fs.stat(`${filename}-wal`))
      return {
        burst: burst.size,
        after: after.size,
        pragma: yield* db.get(sql`PRAGMA journal_size_limit`),
      }
    }).pipe(
      Effect.provide(Layer.fresh(Database.layer({ path: filename }))),
      Effect.provideService(Global.Service, Global.make({ data: tmp.path })),
      Effect.scoped,
    ),
  )

  expect(sizes.burst).toBeGreaterThan(limit)
  expect(sizes.after).toBeLessThanOrEqual(limit)
  // Pinned explicitly: without it the bound depends on how the linked SQLite was built.
  expect(sizes.pragma).toEqual({ journal_size_limit: limit })
})
