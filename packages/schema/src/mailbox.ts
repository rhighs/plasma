export * as Mailbox from "./mailbox.js"

import { Schema } from "effect"
import { ephemeral, inventory } from "./event.js"
import { ascending } from "./identifier.js"
import { optional, statics } from "./schema.js"
import { SessionID } from "./session-id.js"

const IDSchema = Schema.String.check(Schema.isStartsWith("mbx_")).pipe(Schema.brand("Mailbox.ID"))

export const ID = IDSchema.pipe(
  statics((schema: typeof IDSchema) => ({ create: (id?: string) => schema.make(id ?? "mbx_" + ascending()) })),
)
export type ID = typeof ID.Type

/** `request` expects a `result` that names it in `replyTo`; `event` reports something that happened. */
export const Kind = Schema.Literals(["message", "request", "result", "event"])
export type Kind = typeof Kind.Type

export const Info = Schema.Struct({
  id: ID,
  /** A Session ID, or `workflow:<runID>`, `task:<taskID>` or `user` for senders that are not Sessions. */
  from: Schema.String,
  to: SessionID,
  kind: Kind,
  text: Schema.String,
  payload: optional(Schema.Unknown),
  replyTo: optional(ID),
  taskID: optional(Schema.String),
  time: Schema.Struct({
    created: Schema.Finite,
    read: optional(Schema.Finite),
  }),
}).annotate({ identifier: "Mailbox.Info" })
export interface Info extends Schema.Schema.Type<typeof Info> {}

export const SendInput = Schema.Struct({
  to: SessionID,
  kind: optional(Kind),
  text: Schema.String,
  payload: optional(Schema.Unknown),
  replyTo: optional(ID),
}).annotate({ identifier: "Mailbox.SendInput" })
export interface SendInput extends Schema.Schema.Type<typeof SendInput> {}

const Sent = ephemeral({ type: "mailbox.sent", schema: { message: Info } })
const Read = ephemeral({ type: "mailbox.read", schema: { id: ID, to: SessionID, read: Schema.Finite } })

export const Event = { Sent, Read, Definitions: inventory(Sent, Read) }
