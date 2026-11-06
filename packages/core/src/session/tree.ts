export * as SessionTree from "./tree.js"

import { eq, inArray } from "drizzle-orm"
import { Effect } from "effect"
import type { Database } from "../database/database.js"
import type { SessionSchema } from "./schema.js"
import { SessionTable } from "./sql.js"

// An unknown Session is its own root and a dangling parent ends the walk, so neither matches another tree.
export const root = Effect.fnUntraced(function* (db: Database.Interface["db"], sessionID: SessionSchema.ID) {
  let cur = sessionID
  while (true) {
    const found = yield* db
      .select({ parent: SessionTable.parent_id })
      .from(SessionTable)
      .where(eq(SessionTable.id, cur))
      .get()
      .pipe(Effect.orDie)
    if (!found?.parent) return cur
    cur = found.parent
  }
})

export const ids = Effect.fnUntraced(function* (db: Database.Interface["db"], rootID: SessionSchema.ID) {
  const all = [rootID]
  let frontier = [rootID]
  while (frontier.length) {
    const rows = yield* db
      .select({ id: SessionTable.id })
      .from(SessionTable)
      .where(inArray(SessionTable.parent_id, frontier))
      .all()
      .pipe(Effect.orDie)
    frontier = rows.map((row) => row.id).filter((id) => !all.includes(id))
    all.push(...frontier)
  }
  return all
})
