export * as Channel from "./channel.js"

import { Channel } from "@supercode/schema/channel"
import { makeGlobalNode, Node } from "@supercode/util/effect/app-node"
import type { LayerNode } from "@supercode/util/effect/layer-node"
import { and, asc, desc, eq, gt, inArray, like, sql } from "drizzle-orm"
import { Context, Effect, Layer, Schema } from "effect"
import { Bus } from "./bus.js"
import { ChannelMemberTable, ChannelPostTable, ChannelTable } from "./channel/sql.js"
import { Database } from "./database/database.js"
import { escape } from "./mailbox.js"
import { Session } from "./session.js"
import { SessionBackgroundNotice } from "./session/background-notice.js"
import { SessionMessage } from "./session/message.js"
import { SessionSchema } from "./session/schema.js"
import { SessionTable } from "./session/sql.js"
import { Team } from "./team.js"

export const ID = Channel.ID
export type ID = Channel.ID
export const PostID = Channel.PostID
export type PostID = Channel.PostID
export type Info = Channel.Info
export type Post = Channel.Post
export type Rule = Channel.Rule
export type Notify = Channel.Notify
export type Summary = Channel.Summary
export type Digest = Channel.Digest
export const Event = Channel.Event

export const LIMITS = {
  text: 4000,
  perMinute: 6,
  perHour: 60,
  perDay: 500,
  wakesPerHour: 10,
  read: 50,
} as const

const MINUTE = 60_000
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR

export class NotFoundError extends Schema.TaggedError<NotFoundError>()("Channel.NotFoundError", {
  channel: Schema.String,
}) {}

export class RejectedError extends Schema.TaggedError<RejectedError>()("Channel.RejectedError", {
  message: Schema.String,
}) {}

/** The Session whose tree is addressed; `user` acts as the human in that tree instead of as the Session. */
export interface Scope {
  readonly sessionID: SessionSchema.ID
  readonly user?: boolean
}

export interface CreateInput extends Scope {
  readonly name: string
  readonly topic?: string
  readonly members?: ReadonlyArray<SessionSchema.ID>
}

export interface PostInput extends Scope {
  readonly channelID: ID
  readonly text: string
  readonly replyTo?: PostID
  readonly taskID?: string
}

export interface ReadInput extends Scope {
  readonly channelID: ID
  /** Posts after this seq. */
  readonly since?: number
  /** The newest N posts. */
  readonly last?: number
  /** A post and every reply under it. */
  readonly thread?: PostID
}

export interface Pushed {
  readonly sessionID: SessionSchema.ID
  readonly wake: boolean
}

export interface Interface {
  /** A channel by name in the caller's tree; `team` and `tree` are created on first use. */
  readonly resolve: (scope: Scope, name: string) => Effect.Effect<Info, NotFoundError | RejectedError>
  readonly create: (input: CreateInput) => Effect.Effect<Info, RejectedError>
  readonly get: (id: ID) => Effect.Effect<Info, NotFoundError>
  readonly list: (scope: Scope) => Effect.Effect<Summary[]>
  readonly join: (sessionID: SessionSchema.ID, id: ID) => Effect.Effect<void, NotFoundError | RejectedError>
  readonly leave: (sessionID: SessionSchema.ID, id: ID) => Effect.Effect<void, NotFoundError | RejectedError>
  readonly setNotify: (
    sessionID: SessionSchema.ID,
    id: ID,
    notify: Notify,
  ) => Effect.Effect<void, NotFoundError | RejectedError>
  readonly setTopic: (scope: Scope, id: ID, topic: string) => Effect.Effect<Info, NotFoundError | RejectedError>
  readonly post: (
    input: PostInput,
  ) => Effect.Effect<{ readonly post: Post; readonly pushed: Pushed[] }, NotFoundError | RejectedError>
  readonly read: (input: ReadInput) => Effect.Effect<Post[], NotFoundError | RejectedError>
  /** Channels the Session follows that have unread posts. */
  readonly digest: (sessionID: SessionSchema.ID) => Effect.Effect<Digest[]>
  readonly members: (id: ID) => Effect.Effect<SessionSchema.ID[], NotFoundError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/Channel") {}

type Row = typeof ChannelTable.$inferSelect
type PostRow = typeof ChannelPostTable.$inferSelect
type MemberRow = typeof ChannelMemberTable.$inferSelect

export const fromRow = (row: Row): Info => ({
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

export const fromPostRow = (row: PostRow): Post => ({
  id: row.id,
  channelID: row.channel_id,
  seq: row.seq,
  from: row.sender,
  text: row.text,
  ...(row.reply_to !== null ? { replyTo: row.reply_to } : {}),
  mentions: row.mentions,
  ...(row.task_id !== null ? { taskID: row.task_id } : {}),
  time: { created: row.time_created },
})

export function envelope(channel: Pick<Info, "name">, post: Post) {
  const attrs = [
    `channel="#${escape(channel.name)}"`,
    `id="${post.id}"`,
    `from="${escape(post.from)}"`,
    `seq="${post.seq}"`,
    ...(post.replyTo ? [`reply_to="${post.replyTo}"`] : []),
  ].join(" ")
  return `<post ${attrs}>\n${escape(post.text)}\n</post>`
}

export const normalize = (name: string) => name.trim().replace(/^#/, "").toLowerCase()

const NAME = /^[a-z0-9][a-z0-9._-]{0,47}$/
const MENTION = /(?:^|[^\w@])@([\w.:-]+)/g
const AUTO = new Set(["team", "tree"])

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const db = (yield* Database.Service).db
    const bus = yield* Bus.Service
    const sessions = yield* Session.Service
    const teams = yield* Team.Service

    const sent = new Map<string, number[]>()
    const wakes = new Map<SessionSchema.ID, number[]>()

    const recent = (map: Map<string, number[]>, key: string, window: number, now: number) => {
      const times = (map.get(key) ?? []).filter((time) => time > now - window)
      map.set(key, times)
      return times
    }

    const root = Effect.fnUntraced(function* (sessionID: SessionSchema.ID) {
      const first = yield* sessions.get(sessionID).pipe(Effect.orDie)
      let cur = first
      while (cur.parentID) cur = yield* sessions.get(cur.parentID).pipe(Effect.orDie)
      return cur.id
    })

    const tree = Effect.fnUntraced(function* (rootID: SessionSchema.ID) {
      const ids = [rootID]
      let frontier = [rootID]
      while (frontier.length) {
        const rows = yield* db
          .select({ id: SessionTable.id })
          .from(SessionTable)
          .where(inArray(SessionTable.parent_id, frontier))
          .all()
          .pipe(Effect.orDie)
        frontier = rows.map((row) => row.id).filter((id) => !ids.includes(id))
        ids.push(...frontier)
      }
      return ids
    })

    const row = Effect.fnUntraced(function* (id: ID) {
      const found = yield* db.select().from(ChannelTable).where(eq(ChannelTable.id, id)).get().pipe(Effect.orDie)
      if (!found) return yield* new NotFoundError({ channel: id })
      return found
    })

    const byName = (rootID: SessionSchema.ID, name: string) =>
      db
        .select()
        .from(ChannelTable)
        .where(and(eq(ChannelTable.root_session_id, rootID), eq(ChannelTable.name, name)))
        .get()
        .pipe(Effect.orDie)

    const member = (channelID: ID, sessionID: SessionSchema.ID) =>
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

    // Dynamic rules count a Session in until it leaves; static channels count only active member rows.
    const follows = Effect.fnUntraced(function* (channel: Row, sessionID: SessionSchema.ID, own?: MemberRow) {
      if (own) return own.time_left === null
      if (channel.rule === "static") return false
      return (yield* ruleMembers(channel)).includes(sessionID)
    })

    const insert = Effect.fnUntraced(function* (input: {
      rootID: SessionSchema.ID
      name: string
      rule: Rule
      ruleRef?: string
      createdBy: string
      topic?: string
    }) {
      const id = Channel.ID.create()
      yield* db
        .insert(ChannelTable)
        .values({
          id,
          root_session_id: input.rootID,
          name: input.name,
          topic: input.topic ?? null,
          rule: input.rule,
          rule_ref: input.ruleRef ?? null,
          created_by: input.createdBy,
          time_created: Date.now(),
        })
        .onConflictDoNothing()
        .run()
        .pipe(Effect.orDie)
      const created = yield* byName(input.rootID, input.name)
      if (created!.id === id) yield* bus.publish(Channel.Event.Created, { channel: fromRow(created!) })
      return created!
    })

    const auto = Effect.fnUntraced(function* (scope: Scope, rootID: SessionSchema.ID, name: string) {
      const createdBy = scope.user ? "user" : scope.sessionID
      if (name === "tree") return yield* insert({ rootID, name, rule: "tree", createdBy })
      const team = yield* teams.forSession(scope.user ? rootID : scope.sessionID)
      if (!team) return yield* new RejectedError({ message: "#team needs a team; you are not on one." })
      return yield* insert({ rootID, name, rule: "team", ruleRef: team.id, createdBy })
    })

    const scoped = Effect.fnUntraced(function* (scope: Scope, id: ID) {
      const channel = yield* row(id)
      if (channel.root_session_id !== (yield* root(scope.sessionID)))
        return yield* new RejectedError({ message: `Channel ${id} is outside your session tree.` })
      return channel
    })

    const resolve: Interface["resolve"] = Effect.fn("Channel.resolve")(function* (scope, raw) {
      const name = normalize(raw)
      const rootID = yield* root(scope.sessionID)
      const found = yield* byName(rootID, name)
      if (found) return fromRow(found)
      if (AUTO.has(name)) return fromRow(yield* auto(scope, rootID, name))
      return yield* new NotFoundError({ channel: `#${name}` })
    })

    const create: Interface["create"] = Effect.fn("Channel.create")(function* (input) {
      const name = normalize(input.name)
      if (!NAME.test(name))
        return yield* new RejectedError({
          message: `Invalid channel name "${input.name}": use lowercase letters, digits, ".", "_" or "-", up to 48 characters.`,
        })
      if (AUTO.has(name)) return yield* new RejectedError({ message: `#${name} is created automatically.` })
      const rootID = yield* root(input.sessionID)
      if (yield* byName(rootID, name)) return yield* new RejectedError({ message: `#${name} already exists.` })
      const extra = input.members ?? []
      const outside = yield* Effect.filter(extra, (id) =>
        root(id).pipe(
          Effect.map((other) => other !== rootID),
          Effect.catchDefect(() => Effect.succeed(true)),
        ),
      )
      if (outside.length) return yield* new RejectedError({ message: `Not in your session tree: ${outside.join(", ")}` })
      const channel = yield* insert({
        rootID,
        name,
        rule: "static",
        createdBy: input.user ? "user" : input.sessionID,
        ...(input.topic ? { topic: input.topic } : {}),
      })
      const now = Date.now()
      const ids = [...new Set([...(input.user ? [] : [input.sessionID]), ...extra])]
      if (ids.length)
        yield* db
          .insert(ChannelMemberTable)
          .values(ids.map((id) => ({ channel_id: channel.id, session_id: id, time_joined: now })))
          .onConflictDoNothing()
          .run()
          .pipe(Effect.orDie)
      return fromRow(channel)
    })

    const summary = Effect.fnUntraced(function* (scope: Scope, channel: Row) {
      if (scope.user)
        return {
          channel: fromRow(channel),
          member: true,
          notify: "all" as const,
          unread: channel.seq - channel.user_cursor,
          mentions: 0,
        }
      const own = yield* member(channel.id, scope.sessionID)
      const followed = yield* follows(channel, scope.sessionID, own)
      const cursor = own?.cursor ?? 0
      const mentions = followed
        ? (yield* db
            .select({ id: ChannelPostTable.id })
            .from(ChannelPostTable)
            .where(
              and(
                eq(ChannelPostTable.channel_id, channel.id),
                gt(ChannelPostTable.seq, cursor),
                like(ChannelPostTable.mentions, `%"${scope.sessionID}"%`),
              ),
            )
            .all()
            .pipe(Effect.orDie)).length
        : 0
      return {
        channel: fromRow(channel),
        member: followed,
        notify: own?.notify ?? "mentions",
        unread: followed ? channel.seq - cursor : 0,
        mentions,
      }
    })

    const inRoot = (rootID: SessionSchema.ID) =>
      db
        .select()
        .from(ChannelTable)
        .where(eq(ChannelTable.root_session_id, rootID))
        .orderBy(asc(ChannelTable.time_created))
        .all()
        .pipe(Effect.orDie)

    const list: Interface["list"] = Effect.fn("Channel.list")(function* (scope) {
      const rootID = yield* root(scope.sessionID)
      yield* auto(scope, rootID, "tree").pipe(Effect.orDie)
      yield* auto(scope, rootID, "team").pipe(Effect.ignore)
      return yield* Effect.forEach(yield* inRoot(rootID), (channel) => summary(scope, channel))
    })

    const upsert = Effect.fnUntraced(function* (
      sessionID: SessionSchema.ID,
      id: ID,
      set: Partial<Pick<MemberRow, "notify" | "time_left" | "cursor">>,
    ) {
      yield* scoped({ sessionID }, id)
      yield* db
        .insert(ChannelMemberTable)
        .values({ channel_id: id, session_id: sessionID, time_joined: Date.now(), ...set })
        .onConflictDoUpdate({ target: [ChannelMemberTable.channel_id, ChannelMemberTable.session_id], set })
        .run()
        .pipe(Effect.orDie)
    })

    const setTopic: Interface["setTopic"] = Effect.fn("Channel.setTopic")(function* (scope, id, topic) {
      yield* scoped(scope, id)
      yield* db.update(ChannelTable).set({ topic }).where(eq(ChannelTable.id, id)).run().pipe(Effect.orDie)
      const channel = fromRow(yield* row(id))
      yield* bus.publish(Channel.Event.Updated, { channel })
      return channel
    })

    const mentioned = Effect.fnUntraced(function* (scope: Scope, rootID: SessionSchema.ID, text: string) {
      const tokens = [...text.matchAll(MENTION)].map((match) => match[1]!)
      const team = yield* teams.forSession(scope.user ? rootID : scope.sessionID)
      const self = scope.user ? undefined : yield* sessions.get(scope.sessionID).pipe(Effect.orDie)
      const ids = yield* Effect.forEach(tokens, (token) =>
        Effect.gen(function* () {
          if (token === "lead" && team) return [team.leadSessionID]
          if (token === "parent" && self?.parentID) return [self.parentID]
          const teammate = team?.members.find((item) => item.name === token)
          if (teammate) return [teammate.sessionID]
          if (!Schema.is(SessionSchema.ID)(token)) return []
          const other = yield* root(token).pipe(Effect.catchDefect(() => Effect.succeed(undefined)))
          return other === rootID ? [token] : []
        }),
      )
      return { all: tokens.includes("channel"), ids: [...new Set(ids.flat())] }
    })

    const limit = (scope: Scope, channel: Row, text: string, now: number) => {
      if (channel.time_archived !== null) return `#${channel.name} is archived.`
      if (text.length > LIMITS.text) return `Post is ${text.length} characters; the limit is ${LIMITS.text}.`
      if (recent(sent, channel.id, DAY, now).length >= LIMITS.perDay)
        return `#${channel.name} reached its limit of ${LIMITS.perDay} posts per day.`
      if (scope.user) return undefined
      const times = recent(sent, `${channel.id}:${scope.sessionID}`, HOUR, now)
      if (times.filter((time) => time > now - MINUTE).length >= LIMITS.perMinute)
        return `Rate limit: ${LIMITS.perMinute} posts per minute per channel.`
      if (times.length >= LIMITS.perHour) return `Rate limit: ${LIMITS.perHour} posts per hour per channel.`
      return undefined
    }

    const post: Interface["post"] = Effect.fn("Channel.post")(function* (input) {
      const channel = yield* scoped(input, input.channelID)
      const now = Date.now()
      const refused = limit(input, channel, input.text, now)
      if (refused) return yield* new RejectedError({ message: refused })
      const from = input.user ? "user" : input.sessionID
      const mentions = yield* mentioned(input, channel.root_session_id, input.text)
      if (mentions.all && !input.user)
        return yield* new RejectedError({ message: "@channel is reserved for the user." })
      const parent = input.replyTo
        ? yield* db
            .select()
            .from(ChannelPostTable)
            .where(and(eq(ChannelPostTable.id, input.replyTo), eq(ChannelPostTable.channel_id, channel.id)))
            .get()
            .pipe(Effect.orDie)
        : undefined
      if (input.replyTo && !parent)
        return yield* new RejectedError({ message: `Post ${input.replyTo} is not in #${channel.name}.` })

      const id = Channel.PostID.create()
      const created = yield* db
        .transaction((tx) =>
          Effect.gen(function* () {
            const bumped = yield* tx
              .update(ChannelTable)
              .set({ seq: sql`${ChannelTable.seq} + 1` })
              .where(eq(ChannelTable.id, channel.id))
              .returning({ seq: ChannelTable.seq })
              .get()
            const seq = bumped!.seq
            yield* tx
              .insert(ChannelPostTable)
              .values({
                id,
                channel_id: channel.id,
                seq,
                sender: from,
                text: input.text,
                reply_to: input.replyTo ?? null,
                mentions: mentions.ids,
                task_id: input.taskID ?? null,
                time_created: now,
              })
              .run()
            if (!input.user)
              yield* tx
                .update(ChannelMemberTable)
                .set({ cursor: seq })
                .where(
                  and(eq(ChannelMemberTable.channel_id, channel.id), eq(ChannelMemberTable.session_id, input.sessionID)),
                )
                .run()
            return seq
          }),
        )
        .pipe(Effect.orDie)
      if (input.user) yield* db.update(ChannelTable).set({ user_cursor: created }).where(eq(ChannelTable.id, channel.id)).run().pipe(Effect.orDie)
      recent(sent, channel.id, DAY, now).push(now)
      if (!input.user) recent(sent, `${channel.id}:${input.sessionID}`, HOUR, now).push(now)

      const result = fromPostRow(
        (yield* db.select().from(ChannelPostTable).where(eq(ChannelPostTable.id, id)).get().pipe(Effect.orDie))!,
      )
      const info = fromRow(yield* row(channel.id))
      yield* bus.publish(Channel.Event.Posted, { channel: info, post: result })

      const rows = yield* db
        .select()
        .from(ChannelMemberTable)
        .where(eq(ChannelMemberTable.channel_id, channel.id))
        .all()
        .pipe(Effect.orDie)
      const muted = new Set(rows.filter((item) => item.notify === "none").map((item) => item.session_id))
      const loud = rows.filter((item) => item.notify === "all" && item.time_left === null).map((item) => item.session_id)
      const replied = parent && Schema.is(SessionSchema.ID)(parent.sender) ? [parent.sender] : []
      const addressed = new Set([...mentions.ids, ...replied, ...(mentions.all ? yield* ruleMembers(channel) : [])])
      const targets = [...new Set([...addressed, ...loud])].filter((target) => target !== from && !muted.has(target))
      const pushed = yield* Effect.forEach(targets, (target) =>
        Effect.gen(function* () {
          const wake = addressed.has(target) && (yield* allowWake(target, now))
          yield* sessions
            .synthetic({
              sessionID: target,
              id: SessionMessage.ID.make(`msg_${id.slice("chp_".length)}_${target}`),
              text: envelope(info, result),
              description: `Post in #${info.name} from ${from}`,
              metadata: { source: "channel", channelID: info.id, postID: id, from },
              ...(wake ? {} : { resume: false }),
            })
            .pipe(
              Effect.catchTag("Session.SyntheticConflictError", () => Effect.void),
              Effect.catchTag("Session.NotFoundError", () => Effect.void),
            )
          return { sessionID: target, wake }
        }),
      )
      return { post: result, pushed }
    })

    const allowWake = Effect.fnUntraced(function* (target: SessionSchema.ID, now: number) {
      if (!(yield* SessionBackgroundNotice.wakes(sessions, target).pipe(Effect.orElseSucceed(() => false))))
        return false
      const times = (wakes.get(target) ?? []).filter((time) => time > now - HOUR)
      wakes.set(target, times)
      if (times.length >= LIMITS.wakesPerHour) return false
      times.push(now)
      return true
    })

    const read: Interface["read"] = Effect.fn("Channel.read")(function* (input) {
      const channel = yield* scoped(input, input.channelID)
      const own = input.user ? undefined : yield* member(channel.id, input.sessionID)
      const cursor = input.user ? channel.user_cursor : (own?.cursor ?? 0)
      const rows = input.thread
        ? yield* thread(channel.id, input.thread)
        : input.last !== undefined
          ? (yield* db
              .select()
              .from(ChannelPostTable)
              .where(eq(ChannelPostTable.channel_id, channel.id))
              .orderBy(desc(ChannelPostTable.seq))
              .limit(input.last)
              .all()
              .pipe(Effect.orDie)).reverse()
          : yield* db
              .select()
              .from(ChannelPostTable)
              .where(and(eq(ChannelPostTable.channel_id, channel.id), gt(ChannelPostTable.seq, input.since ?? cursor)))
              .orderBy(asc(ChannelPostTable.seq))
              .limit(LIMITS.read)
              .all()
              .pipe(Effect.orDie)
      const top = Math.max(cursor, ...rows.map((item) => item.seq))
      if (top === cursor) return rows.map(fromPostRow)
      if (input.user)
        yield* db.update(ChannelTable).set({ user_cursor: top }).where(eq(ChannelTable.id, channel.id)).run().pipe(Effect.orDie)
      if (!input.user && (yield* follows(channel, input.sessionID, own)))
        yield* upsert(input.sessionID, channel.id, { cursor: top })
      if (!input.user || (yield* follows(channel, input.sessionID, own)))
        yield* bus.publish(Channel.Event.Read, { channelID: channel.id, sessionID: input.sessionID, cursor: top })
      return rows.map(fromPostRow)
    })

    const thread = Effect.fnUntraced(function* (channelID: ID, start: PostID) {
      const rows = yield* db
        .select()
        .from(ChannelPostTable)
        .where(eq(ChannelPostTable.channel_id, channelID))
        .orderBy(asc(ChannelPostTable.seq))
        .all()
        .pipe(Effect.orDie)
      const ids = new Set<string>([start])
      return rows.filter((item) => {
        if (ids.has(item.id)) return true
        if (!item.reply_to || !ids.has(item.reply_to)) return false
        ids.add(item.id)
        return true
      })
    })

    const digest: Interface["digest"] = Effect.fn("Channel.digest")(function* (sessionID) {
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
          return [{ id: channel.id, name: channel.name, unread: info.unread, mentions: info.mentions, lastSender: last?.sender ?? "" }]
        }),
      )
      return entries.flat()
    })

    return Service.of({
      resolve,
      create,
      get: Effect.fn("Channel.get")(function* (id) {
        return fromRow(yield* row(id))
      }),
      list,
      join: Effect.fn("Channel.join")((sessionID, id) => upsert(sessionID, id, { time_left: null })),
      leave: Effect.fn("Channel.leave")((sessionID, id) => upsert(sessionID, id, { time_left: Date.now() })),
      setNotify: Effect.fn("Channel.setNotify")((sessionID, id, notify) => upsert(sessionID, id, { notify })),
      setTopic,
      post,
      read,
      digest,
      members: Effect.fn("Channel.members")(function* (id) {
        return yield* ruleMembers(yield* row(id))
      }),
    })
  }),
)

export const node: LayerNode.Provider<Service, never, typeof Node.tags.values.global> = makeGlobalNode({
  service: Service,
  layer,
  deps: [Database.node, Bus.node, Session.node, Team.node],
})
