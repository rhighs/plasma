export * as Team from "./team.js"

import { Team } from "@supercode/schema/team"
import { makeGlobalNode, Node } from "@supercode/util/effect/app-node"
import type { LayerNode } from "@supercode/util/effect/layer-node"
import { desc, eq } from "drizzle-orm"
import { Context, Effect, Layer } from "effect"
import { Bus } from "./bus.js"
import { Database } from "./database/database.js"
import type { SessionSchema } from "./session/schema.js"
import { TeamTable } from "./team/sql.js"

export const ID = Team.ID
export type ID = Team.ID
export type Info = Team.Info
export type Member = Team.Member
export const Event = Team.Event

export interface Interface {
  /** The lead's team, created on first use. */
  readonly ensure: (leadSessionID: SessionSchema.ID, name?: string) => Effect.Effect<Info>
  readonly addMember: (id: ID, member: Member) => Effect.Effect<Info>
  /** The team a Session leads or belongs to. */
  readonly forSession: (sessionID: SessionSchema.ID) => Effect.Effect<Info | undefined>
  readonly list: () => Effect.Effect<Info[]>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/Team") {}

type Row = typeof TeamTable.$inferSelect

const fromRow = (row: Row): Info => ({
  id: row.id,
  name: row.name,
  leadSessionID: row.lead_session_id,
  members: row.members,
  time: { created: row.time_created, updated: row.time_updated },
})

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const { db } = yield* Database.Service
    const bus = yield* Bus.Service

    const all = () =>
      db
        .select()
        .from(TeamTable)
        .orderBy(desc(TeamTable.time_created))
        .all()
        .pipe(
          Effect.orDie,
          Effect.map((rows) => rows.map(fromRow)),
        )

    const forSession: Interface["forSession"] = Effect.fn("Team.forSession")(function* (sessionID) {
      return (yield* all()).find(
        (team) => team.leadSessionID === sessionID || team.members.some((member) => member.sessionID === sessionID),
      )
    })

    const ensure: Interface["ensure"] = Effect.fn("Team.ensure")(function* (lead, name) {
      const found = (yield* all()).find((team) => team.leadSessionID === lead)
      if (found) return found
      const id = Team.ID.create()
      const now = Date.now()
      yield* db
        .insert(TeamTable)
        .values({ id, name: name ?? "team", lead_session_id: lead, members: [], time_created: now, time_updated: now })
        .run()
        .pipe(Effect.orDie)
      const team = fromRow((yield* db.select().from(TeamTable).where(eq(TeamTable.id, id)).get().pipe(Effect.orDie))!)
      yield* bus.publish(Team.Event.Updated, { team })
      return team
    })

    const addMember: Interface["addMember"] = Effect.fn("Team.addMember")(function* (id, member) {
      const row = yield* db.select().from(TeamTable).where(eq(TeamTable.id, id)).get().pipe(Effect.orDie)
      const members = [...(row?.members ?? []).filter((item) => item.name !== member.name), member]
      yield* db
        .update(TeamTable)
        .set({ members, time_updated: Date.now() })
        .where(eq(TeamTable.id, id))
        .run()
        .pipe(Effect.orDie)
      const team = fromRow((yield* db.select().from(TeamTable).where(eq(TeamTable.id, id)).get().pipe(Effect.orDie))!)
      yield* bus.publish(Team.Event.Updated, { team })
      return team
    })

    return Service.of({ ensure, addMember, forSession, list: all })
  }),
)

export const node: LayerNode.Provider<Service, never, typeof Node.tags.values.global> = makeGlobalNode({
  service: Service,
  layer,
  deps: [Database.node, Bus.node],
})
