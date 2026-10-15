export * as SkillUsage from "./usage.js"

import type { Skill } from "@supercode/schema/skill"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { inArray, sql } from "drizzle-orm"
import { Context, DateTime, Effect, Layer } from "effect"
import { Database } from "../database/database.js"
import type { SessionSchema } from "../session/schema.js"
import { SkillUsageTable } from "./sql.js"

export interface RecordInput {
  readonly skill: Skill.ID
  readonly sessionID: SessionSchema.ID
  readonly caller: Skill.Caller
}

export interface Interface {
  /** Records one load of a skill for a Session. A batch of records for one skill counts each call. */
  readonly record: (input: RecordInput) => Effect.Effect<void>
  /** The given skills with their stats attached; a skill that never loaded carries `{ loads: 0 }`. */
  readonly list: (skills: ReadonlyArray<Skill.Info>) => Effect.Effect<Skill.ListEntry[]>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/SkillUsage") {}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const db = (yield* Database.Service).db
    return Service.of({
      record: Effect.fn("SkillUsage.record")(function* (input) {
        const now = Date.now()
        yield* db
          .insert(SkillUsageTable)
          .values({
            skill_id: input.skill,
            loads: 1,
            last_used_at: now,
            last_session_id: input.sessionID,
            last_caller: input.caller,
          })
          .onConflictDoUpdate({
            target: SkillUsageTable.skill_id,
            set: {
              // Increment in SQL: concurrent loads from different Sessions must each count.
              loads: sql`${SkillUsageTable.loads} + 1`,
              last_used_at: now,
              last_session_id: input.sessionID,
              last_caller: input.caller,
            },
          })
          .run()
          .pipe(Effect.orDie)
      }),
      list: Effect.fn("SkillUsage.list")(function* (skills) {
        const usage = new Map<Skill.ID, Skill.Usage>()
        if (skills.length > 0) {
          const rows = yield* db
            .select()
            .from(SkillUsageTable)
            .where(
              inArray(
                SkillUsageTable.skill_id,
                skills.map((skill) => skill.id),
              ),
            )
            .all()
            .pipe(Effect.orDie)
          for (const row of rows) {
            usage.set(row.skill_id, {
              loads: row.loads,
              lastUsedAt: DateTime.makeUnsafe(row.last_used_at),
              lastSessionID: row.last_session_id,
              lastCaller: row.last_caller,
            })
          }
        }
        return skills.map((skill) => ({ ...skill, usage: usage.get(skill.id) ?? { loads: 0 } }))
      }),
    })
  }),
)

export const node = makeGlobalNode({ service: Service, layer, deps: [Database.node] })
