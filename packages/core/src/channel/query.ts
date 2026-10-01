export * as ChannelQuery from "./query.js"

import type { Channel } from "@supercode/schema/channel"
import { and, asc, count, desc, eq, gt, ne, sql } from "drizzle-orm"
import { Effect } from "effect"
import type { Database } from "../database/database.js"
import type { SessionSchema } from "../session/schema.js"
import { SessionTree } from "../session/tree.js"
import type { Team } from "../team.js"
import { ChannelMemberTable, ChannelPostTable, ChannelTable } from "./sql.js"

export type Row = typeof ChannelTable.$inferSelect
export type MemberRow = typeof ChannelMemberTable.$inferSelect

/** The Session whose tree is addressed; `user` acts as the human in that tree instead of as the Session. */
export interface Scope {
  readonly sessionID: SessionSchema.ID
  readonly user?: boolean
}

export const fromRow = (row: Row): Channel.Info => ({
  id: row.id,
  rootID: row.root_session_id,
  name: row.name,
  ...(row.topic !== null ? { topic: row.topic } : {}),
  rule: row.rule,
  ...(row.rule_ref !== null ? { ruleRef: row.rule_ref } : {}),
  createdBy: row.created_by,
  seq: row.seq,
  time: { created: row.time_created, ...(row.time_archived !== null ? { archived: row.time_archived } : {}) },
})

// Read-only channel queries with no Session service dependency, so session instructions can use them without an import cycle.
export function make(db: Database.Interface["db"], teams: Team.Interface) {
  const root = (sessionID: SessionSchema.ID) => SessionTree.root(db, sessionID)
  const tree = (rootID: SessionSchema.ID) => SessionTree.ids(db, rootID)

  const member = (channelID: Channel.ID, sessionID: SessionSchema.ID) =>
    db
      .select()
      .from(ChannelMemberTable)
      .where(and(eq(ChannelMemberTable.channel_id, channelID), eq(ChannelMemberTable.session_id, sessionID)))
      .get()
      .pipe(Effect.orDie)

  const teamOf = Effect.fnUntraced(function* (id: string | null) {
    return (yield* teams.list()).find((team) => team.id === id)
  })

  const ruleMembers = Effect.fnUntraced(function* (channel: Row) {
    if (channel.rule === "tree") return yield* tree(channel.root_session_id)
    if (channel.rule === "team") {
      const team = yield* teamOf(channel.rule_ref)
      return team ? [team.leadSessionID, ...team.members.map((item) => item.sessionID)] : []
    }
    const rows = yield* db
      .select()
      .from(ChannelMemberTable)
      .where(eq(ChannelMemberTable.channel_id, channel.id))
      .all()
      .pipe(Effect.orDie)
    return rows.filter((item) => item.time_left === null).map((item) => item.session_id)
  })

  // Dynamic rules count a Session in until it leaves; explicit-membership channels count only member rows.
  const follows = Effect.fnUntraced(function* (channel: Row, sessionID: SessionSchema.ID, own?: MemberRow) {
    if (own) return own.time_left === null
    if (channel.rule === "static" || channel.rule === "room") return false
    if (channel.rule === "tree") return true
    return (yield* ruleMembers(channel)).includes(sessionID)
  })

  /**
   * Room members who have not spoken since the user last spoke. A room round wakes
   * each voice once, so agents answer each other and then the room rests until the
   * user speaks again.
   */
  const quiet = Effect.fnUntraced(function* (channel: Row, sender: string) {
    const last = yield* db
      .select({ seq: ChannelPostTable.seq })
      .from(ChannelPostTable)
      .where(and(eq(ChannelPostTable.channel_id, channel.id), eq(ChannelPostTable.sender, "user")))
      .orderBy(desc(ChannelPostTable.seq))
      .limit(1)
      .get()
      .pipe(Effect.orDie)
    const spoken = new Set(
      (yield* db
        .select({ sender: ChannelPostTable.sender })
        .from(ChannelPostTable)
        .where(and(eq(ChannelPostTable.channel_id, channel.id), gt(ChannelPostTable.seq, last?.seq ?? 0)))
        .all()
        .pipe(Effect.orDie)).map((row) => row.sender),
    )
    return (yield* ruleMembers(channel)).filter((id) => id !== sender && !spoken.has(id))
  })

  const inRoot = (rootID: SessionSchema.ID) =>
    db
      .select()
      .from(ChannelTable)
      .where(eq(ChannelTable.root_session_id, rootID))
      .orderBy(asc(ChannelTable.time_created))
      .all()
      .pipe(Effect.orDie)

  // Unread excludes the reader's own posts; mentions match the JSON array exactly, not by LIKE.
  const counts = (channelID: Channel.ID, cursor: number, reader: string) =>
    db
      .select({
        unread: count(),
        mentions: sql<number>`coalesce(sum(exists(select 1 from json_each(${ChannelPostTable.mentions}) where value = ${reader})), 0)`,
      })
      .from(ChannelPostTable)
      .where(
        and(
          eq(ChannelPostTable.channel_id, channelID),
          gt(ChannelPostTable.seq, cursor),
          ne(ChannelPostTable.sender, reader),
        ),
      )
      .get()
      .pipe(
        Effect.orDie,
        Effect.map((row) => ({ unread: row?.unread ?? 0, mentions: Number(row?.mentions ?? 0) })),
      )

  const summary = Effect.fnUntraced(function* (scope: Scope, channel: Row) {
    if (scope.user)
      return {
        channel: fromRow(channel),
        member: true,
        notify: "all" as const,
        unread: (yield* counts(channel.id, channel.user_cursor, "user")).unread,
        mentions: 0,
      }
    const own = yield* member(channel.id, scope.sessionID)
    const followed = yield* follows(channel, scope.sessionID, own)
    const found = followed ? yield* counts(channel.id, own?.cursor ?? 0, scope.sessionID) : { unread: 0, mentions: 0 }
    return {
      channel: fromRow(channel),
      member: followed,
      notify: own?.notify ?? "mentions",
      unread: found.unread,
      mentions: found.mentions,
    }
  })

  const digest = Effect.fn("Channel.digest")(function* (sessionID: SessionSchema.ID) {
    const rootID = yield* root(sessionID)
    const entries = yield* Effect.forEach(yield* inRoot(rootID), (channel) =>
      Effect.gen(function* () {
        const info = yield* summary({ sessionID }, channel)
        if (!info.member || info.unread <= 0) return []
        const last = yield* db
          .select({ sender: ChannelPostTable.sender })
          .from(ChannelPostTable)
          .where(eq(ChannelPostTable.channel_id, channel.id))
          .orderBy(desc(ChannelPostTable.seq))
          .limit(1)
          .get()
          .pipe(Effect.orDie)
        return [
          {
            id: channel.id,
            name: channel.name,
            unread: info.unread,
            mentions: info.mentions,
            lastSender: last?.sender ?? "",
          },
        ]
      }),
    )
    return entries.flat()
  })

  return { root, tree, member, teamOf, ruleMembers, follows, quiet, inRoot, summary, digest }
}
