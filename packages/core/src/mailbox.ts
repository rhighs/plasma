export * as Mailbox from "./mailbox.js"

import { Mailbox } from "@supercode/schema/mailbox"
import { makeGlobalNode, Node } from "@supercode/util/effect/app-node"
import type { LayerNode } from "@supercode/util/effect/layer-node"
import { and, desc, eq, inArray, isNull } from "drizzle-orm"
import { Context, Effect, Layer, Schema, Stream } from "effect"
import { Bus } from "./bus.js"
import { Database } from "./database/database.js"
import { Session } from "./session.js"
import { SessionBackgroundNotice } from "./session/background-notice.js"
import { SessionEvent } from "./session/event.js"
import { SessionMessage } from "./session/message.js"
import type { SessionSchema } from "./session/schema.js"
import { SessionTree } from "./session/tree.js"
import { MailboxTable } from "./mailbox/sql.js"

export const ID = Mailbox.ID
export type ID = Mailbox.ID
export type Kind = Mailbox.Kind
export type Info = Mailbox.Info
export const Event = Mailbox.Event

export class NotFoundError extends Schema.TaggedError<NotFoundError>()("Mailbox.NotFoundError", {
  id: Schema.String,
}) {}

export interface SendInput {
  /** A Session ID, or `workflow:<runID>`, `task:<taskID>`, `user` for senders that are not Sessions. */
  readonly from: string
  readonly to: SessionSchema.ID
  readonly kind?: Kind
  readonly text: string
  readonly payload?: unknown
  readonly replyTo?: ID
  readonly taskID?: string
  /** The text admitted into the recipient's inbox. Defaults to a `<message>` envelope around `text`. */
  readonly content?: string
  /** The recipient inbox entry. Reusing an ID makes redelivery after a restart idempotent. */
  readonly inboxID?: SessionMessage.ID
  readonly description?: string
  readonly metadata?: Record<string, unknown>
  /** Whether delivery wakes an idle recipient. Defaults to waking unless the user stopped it. */
  readonly resume?: boolean
}

export interface ListInput {
  readonly to: SessionSchema.ID
  readonly unread?: boolean
  readonly limit?: number
}

export interface Tree {
  readonly rootID: SessionSchema.ID
  readonly sessions: SessionSchema.ID[]
  /** The newest messages sent to any Session in the tree, oldest first. */
  readonly data: Info[]
}

export const TREE_LIMIT = 500

export interface Interface {
  readonly send: (input: SendInput) => Effect.Effect<Info, Session.NotFoundError | Session.NativeExecutionRequiredError>
  readonly get: (id: ID) => Effect.Effect<Info, NotFoundError>
  readonly list: (input: ListInput) => Effect.Effect<Info[]>
  readonly markRead: (id: ID) => Effect.Effect<Info, NotFoundError>
  readonly tree: (sessionID: SessionSchema.ID) => Effect.Effect<Tree>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/Mailbox") {}

type Row = typeof MailboxTable.$inferSelect

export function fromRow(row: Row): Info {
  return {
    id: row.id,
    from: row.sender,
    to: row.recipient,
    kind: row.kind,
    text: row.text,
    ...(row.payload !== null && row.payload !== undefined ? { payload: row.payload } : {}),
    ...(row.reply_to ? { replyTo: row.reply_to } : {}),
    ...(row.task_id ? { taskID: row.task_id } : {}),
    time: { created: row.time_created, ...(row.time_read !== null ? { read: row.time_read } : {}) },
  }
}

export function envelope(input: Pick<Info, "id" | "from" | "kind" | "text" | "replyTo">) {
  const attrs = [
    `id="${escape(input.id)}"`,
    `from="${escape(input.from)}"`,
    `kind="${escape(input.kind)}"`,
    ...(input.replyTo ? [`reply_to="${escape(input.replyTo)}"`] : []),
  ].join(" ")
  return `<message ${attrs}>\n${escape(input.text)}\n</message>`
}

// Message text is untrusted: escaping keeps it from closing the envelope or forging attributes.
export const escape = (text: string) =>
  text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;")

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const { db } = yield* Database.Service
    const bus = yield* Bus.Service
    const sessions = yield* Session.Service

    const read = Effect.fnUntraced(function* (id: ID) {
      const row = yield* db.select().from(MailboxTable).where(eq(MailboxTable.id, id)).get().pipe(Effect.orDie)
      if (!row) return yield* new NotFoundError({ id })
      return fromRow(row)
    })

    const markRead = Effect.fn("Mailbox.markRead")(function* (id: ID) {
      const now = Date.now()
      const updated = yield* db
        .update(MailboxTable)
        .set({ time_read: now })
        .where(and(eq(MailboxTable.id, id), isNull(MailboxTable.time_read)))
        .returning()
        .all()
        .pipe(Effect.orDie)
      const message = yield* read(id)
      if (updated.length > 0) yield* bus.publish(Mailbox.Event.Read, { id, to: message.to, read: now })
      return message
    })

    yield* bus.subscribe(SessionEvent.InboxDelivered).pipe(
      Stream.runForEach((event) =>
        db
          .select({ id: MailboxTable.id })
          .from(MailboxTable)
          .where(and(eq(MailboxTable.inbox_id, event.data.inboxID), isNull(MailboxTable.time_read)))
          .all()
          .pipe(
            Effect.orDie,
            Effect.flatMap((rows) => Effect.forEach(rows, (row) => markRead(row.id).pipe(Effect.ignore))),
          ),
      ),
      Effect.catchCause((cause) => Effect.logError("mailbox read tracking stopped", cause)),
      Effect.forkScoped({ startImmediately: true }),
    )

    const send: Interface["send"] = Effect.fn("Mailbox.send")(function* (input) {
      const id = Mailbox.ID.create()
      const kind = input.kind ?? "message"
      const inboxID = input.inboxID ?? SessionMessage.ID.make("msg_" + id.slice("mbx_".length))
      const resume = input.resume ?? (yield* SessionBackgroundNotice.wakes(sessions, input.to))
      yield* db
        .insert(MailboxTable)
        .values({
          id,
          sender: input.from,
          recipient: input.to,
          kind,
          text: input.text,
          payload: input.payload ?? null,
          reply_to: input.replyTo ?? null,
          task_id: input.taskID ?? null,
          inbox_id: inboxID,
          time_created: Date.now(),
        })
        .run()
        .pipe(Effect.orDie)
      const message = yield* read(id).pipe(Effect.orDie)
      yield* bus.publish(Mailbox.Event.Sent, { message })
      yield* sessions
        .synthetic({
          sessionID: input.to,
          id: inboxID,
          text: input.content ?? envelope(message),
          description: input.description ?? `Message from ${input.from}`,
          metadata: { source: "mailbox", mailboxID: id, from: input.from, kind, ...input.metadata },
          ...(resume ? {} : { resume: false }),
        })
        .pipe(Effect.catchTag("Session.SyntheticConflictError", () => Effect.void))
      return message
    })

    const list: Interface["list"] = Effect.fn("Mailbox.list")(function* (input) {
      const rows = yield* db
        .select()
        .from(MailboxTable)
        .where(and(eq(MailboxTable.recipient, input.to), input.unread ? isNull(MailboxTable.time_read) : undefined))
        .orderBy(desc(MailboxTable.time_created))
        .limit(input.limit ?? 50)
        .all()
        .pipe(Effect.orDie)
      return rows.map(fromRow).reverse()
    })

    const tree: Interface["tree"] = Effect.fn("Mailbox.tree")(function* (sessionID) {
      const rootID = yield* SessionTree.root(db, sessionID)
      const sessions = yield* SessionTree.ids(db, rootID)
      const rows = yield* db
        .select()
        .from(MailboxTable)
        .where(inArray(MailboxTable.recipient, sessions))
        .orderBy(desc(MailboxTable.time_created), desc(MailboxTable.id))
        .limit(TREE_LIMIT)
        .all()
        .pipe(Effect.orDie)
      return { rootID, sessions, data: rows.map(fromRow).reverse() }
    })

    return Service.of({ send, get: Effect.fn("Mailbox.get")((id) => read(id)), list, markRead, tree })
  }),
)

export const node: LayerNode.Provider<Service, never, typeof Node.tags.values.global> = makeGlobalNode({
  service: Service,
  layer,
  deps: [Database.node, Bus.node, Session.node],
})
