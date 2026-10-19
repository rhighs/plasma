export * as Channel from "./channel.js"

import { Channel } from "@supercode/schema/channel"
import { makeGlobalNode, Node } from "@supercode/util/effect/app-node"
import type { LayerNode } from "@supercode/util/effect/layer-node"
import { and, asc, count, desc, eq, gt, ne, sql } from "drizzle-orm"
import { Context, Effect, Layer, Schema } from "effect"
import { Bus } from "./bus.js"
import { ChannelQuery } from "./channel/query.js"
import { ChannelMemberTable, ChannelPostTable, ChannelTable } from "./channel/sql.js"
import { Database } from "./database/database.js"
import { escape } from "./mailbox.js"
import { Session } from "./session.js"
import { SessionBackgroundNotice } from "./session/background-notice.js"
import { SessionMessage } from "./session/message.js"
import { SessionSchema } from "./session/schema.js"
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
  pushesPerHour: 30,
  read: 50,
  topic: 200,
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

export type Scope = ChannelQuery.Scope

export interface CreateInput extends Scope {
  readonly name: string
  readonly topic?: string
  readonly members?: ReadonlyArray<SessionSchema.ID>
  /**
   * Opaque plugin-owned marker stored on the channel. Core never interprets it; plugins
   * (such as rooms) use it to recognize the channels they manage.
   */
  readonly ruleRef?: string
}

export interface PostInput extends Scope {
  readonly id?: PostID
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
  /** The channel's posts without touching any read cursor; the caller decides what to do with them. */
  readonly history: (input: ReadInput) => Effect.Effect<Post[], NotFoundError | RejectedError>
  /** Active member rows, including their notify preference; a Session that left is omitted. */
  readonly memberships: (
    id: ID,
  ) => Effect.Effect<ReadonlyArray<{ readonly sessionID: SessionSchema.ID; readonly notify: Notify }>, NotFoundError>
  /** Channels the Session follows that have unread posts. */
  readonly digest: (sessionID: SessionSchema.ID) => Effect.Effect<Digest[]>
  readonly members: (id: ID) => Effect.Effect<SessionSchema.ID[], NotFoundError>
  /** Remove a channel and everything in it. */
  readonly remove: (id: ID) => Effect.Effect<void, NotFoundError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/Channel") {}

type Row = ChannelQuery.Row
type PostRow = typeof ChannelPostTable.$inferSelect
type MemberRow = ChannelQuery.MemberRow

const fromRow = ChannelQuery.fromRow

const fromPostRow = (row: PostRow): Post => ({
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
const TRAILING = /[.:-]+$/
const AUTO = new Set(["team", "tree"])

export const validName = (name: string) => NAME.test(name)

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const db = (yield* Database.Service).db
    const bus = yield* Bus.Service
    const sessions = yield* Session.Service
    const teams = yield* Team.Service
    const query = ChannelQuery.make(db, teams)

    // Wake and push budgets live in process memory: a restart forgets them, unlike the durable post limits.
    const wakes = new Map<SessionSchema.ID, number[]>()
    const pushes = new Map<SessionSchema.ID, number[]>()

    const recent = (map: Map<SessionSchema.ID, number[]>, key: SessionSchema.ID, now: number) => {
      const times = (map.get(key) ?? []).filter((time) => time > now - HOUR)
      map.set(key, times)
      return times
    }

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
      if (channel.root_session_id !== (yield* query.root(scope.sessionID)))
        return yield* new RejectedError({ message: `Channel ${id} is outside your session tree.` })
      return channel
    })

    const resolve: Interface["resolve"] = Effect.fn("Channel.resolve")(function* (scope, raw) {
      const name = normalize(raw)
      const rootID = yield* query.root(scope.sessionID)
      const found = yield* byName(rootID, name)
      if (found) return fromRow(found)
      if (AUTO.has(name)) return fromRow(yield* auto(scope, rootID, name))
      return yield* new NotFoundError({ channel: `#${name}` })
    })

    const create: Interface["create"] = Effect.fn("Channel.create")(function* (input) {
      const name = normalize(input.name)
      if (!validName(name))
        return yield* new RejectedError({
          message: `Invalid channel name "${input.name}": use lowercase letters, digits, ".", "_" or "-", up to 48 characters.`,
        })
      if (AUTO.has(name)) return yield* new RejectedError({ message: `#${name} is created automatically.` })
      const rootID = yield* query.root(input.sessionID)
      if (yield* byName(rootID, name)) return yield* new RejectedError({ message: `#${name} already exists.` })
      const extra = input.members ?? []
      const outside = yield* Effect.filter(extra, (id) => query.root(id).pipe(Effect.map((other) => other !== rootID)))
      if (outside.length)
        return yield* new RejectedError({ message: `Not in your session tree: ${outside.join(", ")}` })
      if (input.topic !== undefined) yield* checkTopic(input.topic)
      const channel = yield* insert({
        rootID,
        name,
        rule: "static",
        createdBy: input.user ? "user" : input.sessionID,
        ...(input.topic ? { topic: input.topic } : {}),
        ...(input.ruleRef ? { ruleRef: input.ruleRef } : {}),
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

    const checkTopic = (topic: string) =>
      /[\r\n]/.test(topic) || topic.length > LIMITS.topic
        ? new RejectedError({ message: `A topic is one line of at most ${LIMITS.topic} characters.` })
        : Effect.void

    const list: Interface["list"] = Effect.fn("Channel.list")(function* (scope) {
      const rootID = yield* query.root(scope.sessionID)
      if (!(yield* byName(rootID, "tree"))) yield* auto(scope, rootID, "tree").pipe(Effect.orDie)
      if (!(yield* byName(rootID, "team"))) yield* auto(scope, rootID, "team").pipe(Effect.ignore)
      return yield* Effect.forEach(yield* query.inRoot(rootID), (channel) => query.summary(scope, channel))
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
      yield* checkTopic(topic)
      yield* db.update(ChannelTable).set({ topic }).where(eq(ChannelTable.id, id)).run().pipe(Effect.orDie)
      const channel = fromRow(yield* row(id))
      yield* bus.publish(Channel.Event.Updated, { channel })
      return channel
    })

    const mentioned = Effect.fnUntraced(function* (scope: Scope, channel: Row, text: string) {
      const tokens = [...text.matchAll(MENTION)].map((match) => match[1]!.replace(TRAILING, ""))
      const team = yield* teams.forSession(scope.user ? channel.root_session_id : scope.sessionID)
      const self = scope.user ? undefined : yield* sessions.get(scope.sessionID).pipe(Effect.orDie)
      // A channel's members are addressable by their Session title, so the user can talk to them by name.
      // Built on first use: most posts mention nobody, and a tree can be large.
      let byName: Map<string, SessionSchema.ID> | undefined
      const resolveName = Effect.fnUntraced(function* (token: string) {
        byName ??= new Map(
          (yield* Effect.forEach(yield* query.ruleMembers(channel), (id) =>
            sessions.get(id).pipe(
              Effect.map((info) => [info.title?.trim() ?? "", id] as const),
              Effect.orElseSucceed(() => ["", id] as const),
            ),
          )).filter(([title]) => title.length > 0),
        )
        return byName.get(token)
      })
      const ids = yield* Effect.forEach(tokens, (token) =>
        Effect.gen(function* () {
          if (token === "lead" && team) return [team.leadSessionID]
          if (token === "parent" && self?.parentID) return [self.parentID]
          const teammate = team?.members.find((item) => item.name === token)
          if (teammate) return [teammate.sessionID]
          if (!Schema.is(SessionSchema.ID)(token)) {
            const named = yield* resolveName(token)
            return named === undefined ? [] : [named]
          }
          return (yield* query.root(token)) === channel.root_session_id ? [token] : []
        }),
      )
      return { all: tokens.includes("channel"), ids: [...new Set(ids.flat())] }
    })

    const limit = (channel: Row, text: string) => {
      if (channel.time_archived !== null) return `#${channel.name} is archived.`
      if (text.length > LIMITS.text) return `Post is ${text.length} characters; the limit is ${LIMITS.text}.`
      return undefined
    }

    const post: Interface["post"] = Effect.fn("Channel.post")(function* (input) {
      const channel = yield* scoped(input, input.channelID)
      const prior = input.id
        ? yield* db.select().from(ChannelPostTable).where(eq(ChannelPostTable.id, input.id)).get().pipe(Effect.orDie)
        : undefined
      if (prior) {
        const same =
          prior.channel_id === channel.id &&
          prior.sender === (input.user ? "user" : input.sessionID) &&
          prior.text === input.text &&
          prior.reply_to === (input.replyTo ?? null)
        if (!same)
          return yield* new RejectedError({ message: `Post id ${prior.id} was already used for another post.` })
        return { post: fromPostRow(prior), pushed: [] }
      }
      const now = Date.now()
      const refused = limit(channel, input.text)
      if (refused) return yield* new RejectedError({ message: refused })
      const from = input.user ? "user" : input.sessionID
      const mentions = yield* mentioned(input, channel, input.text)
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

      const id = Channel.PostID.create(input.id)
      const created = yield* db
        .transaction((tx) =>
          Effect.gen(function* () {
            // Counted inside the transaction from durable rows, so parallel posts and restarts cannot slip past.
            const since = (window: number, sender?: string) =>
              tx
                .select({ n: count() })
                .from(ChannelPostTable)
                .where(
                  and(
                    eq(ChannelPostTable.channel_id, channel.id),
                    gt(ChannelPostTable.time_created, now - window),
                    sender ? eq(ChannelPostTable.sender, sender) : ne(ChannelPostTable.sender, "user"),
                  ),
                )
                .get()
                .pipe(Effect.map((row) => row?.n ?? 0))
            if (!input.user) {
              if ((yield* since(DAY)) >= LIMITS.perDay)
                return {
                  ok: false as const,
                  refused: `#${channel.name} reached its limit of ${LIMITS.perDay} agent posts per day.`,
                }
              if ((yield* since(MINUTE, from)) >= LIMITS.perMinute)
                return { ok: false as const, refused: `Rate limit: ${LIMITS.perMinute} posts per minute per channel.` }
              if ((yield* since(HOUR, from)) >= LIMITS.perHour)
                return { ok: false as const, refused: `Rate limit: ${LIMITS.perHour} posts per hour per channel.` }
            }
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
            // A sender's own post moves its cursor only when nothing unread sits before it.
            if (input.user && channel.user_cursor === seq - 1)
              yield* tx.update(ChannelTable).set({ user_cursor: seq }).where(eq(ChannelTable.id, channel.id)).run()
            const own = input.user
              ? undefined
              : yield* tx
                  .select()
                  .from(ChannelMemberTable)
                  .where(
                    and(
                      eq(ChannelMemberTable.channel_id, channel.id),
                      eq(ChannelMemberTable.session_id, input.sessionID),
                    ),
                  )
                  .get()
            if (!input.user && (own || channel.rule !== "static") && (own?.cursor ?? 0) === seq - 1)
              yield* tx
                .insert(ChannelMemberTable)
                .values({ channel_id: channel.id, session_id: input.sessionID, time_joined: now, cursor: seq })
                .onConflictDoUpdate({
                  target: [ChannelMemberTable.channel_id, ChannelMemberTable.session_id],
                  set: { cursor: seq },
                })
                .run()
            return { ok: true as const, seq }
          }),
        )
        .pipe(Effect.orDie)
      if (!created.ok) return yield* new RejectedError({ message: created.refused })

      const result: Post = {
        id,
        channelID: channel.id,
        seq: created.seq,
        from,
        text: input.text,
        ...(input.replyTo ? { replyTo: input.replyTo } : {}),
        mentions: mentions.ids,
        ...(input.taskID ? { taskID: input.taskID } : {}),
        time: { created: now },
      }
      const info = fromRow({ ...channel, seq: created.seq })
      yield* bus.publish(Channel.Event.Posted, { channel: info, post: result })

      const rows = yield* db
        .select()
        .from(ChannelMemberTable)
        .where(eq(ChannelMemberTable.channel_id, channel.id))
        .all()
        .pipe(Effect.orDie)
      const muted = new Set(rows.filter((item) => item.notify === "none").map((item) => item.session_id))
      // A static channel with a `ruleRef` is owned by an external rule, which decides who a post
      // wakes. Core still delivers direct address and leaves ambient `notify: "all"` delivery to it.
      const owned = channel.rule === "static" && channel.rule_ref !== null
      const loud = owned
        ? []
        : rows.filter((item) => item.notify === "all" && item.time_left === null).map((item) => item.session_id)
      const replied = parent && Schema.is(SessionSchema.ID)(parent.sender) ? [parent.sender] : []
      const addressed = new Set([
        ...mentions.ids,
        ...replied,
        ...(mentions.all ? yield* query.ruleMembers(channel) : []),
      ])
      const targets = [...new Set([...addressed, ...loud])].filter((target) => target !== from && !muted.has(target))
      const pushed = yield* Effect.forEach(targets, (target) =>
        Effect.gen(function* () {
          const budget = recent(pushes, target, now)
          if (budget.length >= LIMITS.pushesPerHour) return []
          budget.push(now)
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
          return [{ sessionID: target, wake }]
        }).pipe(
          Effect.catchCause((cause) =>
            Effect.logWarning("channel push failed", { postID: id, target, cause }).pipe(Effect.as([])),
          ),
        ),
      )
      return { post: result, pushed: pushed.flat() }
    })

    // Only a wake that actually starts an idle Session spends a slot; a running Session takes the post at its next step.
    const allowWake = Effect.fnUntraced(function* (target: SessionSchema.ID, now: number) {
      if (!(yield* SessionBackgroundNotice.wakes(sessions, target).pipe(Effect.orElseSucceed(() => false))))
        return false
      if ((yield* sessions.active).has(target)) return true
      const times = recent(wakes, target, now)
      if (times.length >= LIMITS.wakesPerHour) return false
      times.push(now)
      return true
    })

    const selectPosts = (
      channelID: ID,
      input: Pick<ReadInput, "since" | "last" | "thread">,
      fallback: number,
    ): Effect.Effect<PostRow[], never> =>
      input.thread
        ? thread(channelID, input.thread)
        : input.last !== undefined
          ? db
              .select()
              .from(ChannelPostTable)
              .where(eq(ChannelPostTable.channel_id, channelID))
              .orderBy(desc(ChannelPostTable.seq))
              .limit(Math.max(1, Math.min(Math.floor(input.last), LIMITS.read)))
              .all()
              .pipe(
                Effect.orDie,
                Effect.map((rows) => rows.toReversed()),
              )
          : db
              .select()
              .from(ChannelPostTable)
              .where(and(eq(ChannelPostTable.channel_id, channelID), gt(ChannelPostTable.seq, input.since ?? fallback)))
              .orderBy(asc(ChannelPostTable.seq))
              .limit(LIMITS.read)
              .all()
              .pipe(Effect.orDie)

    const read: Interface["read"] = Effect.fn("Channel.read")(function* (input) {
      const channel = yield* scoped(input, input.channelID)
      const own = input.user ? undefined : yield* query.member(channel.id, input.sessionID)
      const cursor = input.user ? channel.user_cursor : (own?.cursor ?? 0)
      const unread = !input.thread && input.since === undefined && input.last === undefined
      const rows = yield* selectPosts(channel.id, input, cursor)
      // Only a contiguous unread read may move the cursor; thread and ranged reads skip posts in between.
      const top = rows.reduce((max, item) => Math.max(max, item.seq), cursor)
      if (!unread || top === cursor) return rows.map(fromPostRow)
      if (input.user)
        yield* db
          .update(ChannelTable)
          .set({ user_cursor: top })
          .where(eq(ChannelTable.id, channel.id))
          .run()
          .pipe(Effect.orDie)
      const follows = !input.user && (yield* query.follows(channel, input.sessionID, own))
      if (follows) yield* upsert(input.sessionID, channel.id, { cursor: top })
      if (input.user || follows)
        yield* bus.publish(Channel.Event.Read, { channelID: channel.id, sessionID: input.sessionID, cursor: top })
      return rows.map(fromPostRow)
    })

    const history: Interface["history"] = Effect.fn("Channel.history")(function* (input) {
      const channel = yield* scoped(input, input.channelID)
      const rows = yield* selectPosts(channel.id, input, 0)
      return rows.map(fromPostRow)
    })

    const memberships: Interface["memberships"] = Effect.fn("Channel.memberships")(function* (id) {
      yield* row(id)
      const rows = yield* db
        .select()
        .from(ChannelMemberTable)
        .where(eq(ChannelMemberTable.channel_id, id))
        .all()
        .pipe(Effect.orDie)
      return rows
        .filter((item) => item.time_left === null)
        .map((item) => ({ sessionID: item.session_id, notify: item.notify }))
    })

    const thread = (channelID: ID, start: PostID) =>
      db
        .select()
        .from(ChannelPostTable)
        .where(
          sql`${ChannelPostTable.id} IN (WITH RECURSIVE chain(id) AS (SELECT id FROM channel_post WHERE id = ${start} AND channel_id = ${channelID} UNION SELECT channel_post.id FROM channel_post JOIN chain ON channel_post.reply_to = chain.id) SELECT id FROM chain)`,
        )
        .orderBy(asc(ChannelPostTable.seq))
        .limit(LIMITS.read)
        .all()
        .pipe(Effect.orDie)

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
      history,
      memberships,
      digest: query.digest,
      members: Effect.fn("Channel.members")(function* (id) {
        return yield* query.ruleMembers(yield* row(id))
      }),
      remove: Effect.fn("Channel.remove")(function* (id) {
        yield* row(id)
        yield* db.delete(ChannelTable).where(eq(ChannelTable.id, id)).run().pipe(Effect.orDie)
        yield* bus.publish(Channel.Event.Deleted, { channelID: id })
      }),
    })
  }),
)

export const node: LayerNode.Provider<Service, never, typeof Node.tags.values.global> = makeGlobalNode({
  service: Service,
  layer,
  deps: [Database.node, Bus.node, Session.node, Team.node],
})
