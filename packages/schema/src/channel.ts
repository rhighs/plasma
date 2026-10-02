export * as Channel from "./channel.js"

import { Schema } from "effect"
import { ephemeral, inventory } from "./event.js"
import { ascending } from "./identifier.js"
import { optional, statics } from "./schema.js"
import { SessionID } from "./session-id.js"

const IDSchema = Schema.String.check(Schema.isStartsWith("chn_")).pipe(Schema.brand("Channel.ID"))

export const ID = IDSchema.pipe(
  statics((schema: typeof IDSchema) => ({ create: (id?: string) => schema.make(id ?? "chn_" + ascending()) })),
)
export type ID = typeof ID.Type

const PostIDSchema = Schema.String.check(Schema.isStartsWith("chp_")).pipe(Schema.brand("Channel.PostID"))

export const PostID = PostIDSchema.pipe(
  statics((schema: typeof PostIDSchema) => ({ create: (id?: string) => schema.make(id ?? "chp_" + ascending()) })),
)
export type PostID = typeof PostID.Type

/** Who belongs: explicit members (`static` or `room`), a team's lead and members, or every Session under the root. */
export const Rule = Schema.Literals(["static", "room", "team", "tree"])
export type Rule = typeof Rule.Type

/** `all` pushes every post, `mentions` pushes mentions and replies, `none` shows the digest only. */
export const Notify = Schema.Literals(["all", "mentions", "none"])
export type Notify = typeof Notify.Type

export const Info = Schema.Struct({
  id: ID,
  rootID: SessionID,
  name: Schema.String,
  topic: optional(Schema.String),
  rule: Rule,
  ruleRef: optional(Schema.String),
  /** A Session ID, or `user`. */
  createdBy: Schema.String,
  seq: Schema.Finite,
  time: Schema.Struct({
    created: Schema.Finite,
    archived: optional(Schema.Finite),
  }),
}).annotate({ identifier: "Channel.Info" })
export interface Info extends Schema.Schema.Type<typeof Info> {}

export const Post = Schema.Struct({
  id: PostID,
  channelID: ID,
  seq: Schema.Finite,
  /** A Session ID, or `user`. */
  from: Schema.String,
  text: Schema.String,
  replyTo: optional(PostID),
  mentions: Schema.Array(SessionID),
  taskID: optional(Schema.String),
  time: Schema.Struct({ created: Schema.Finite }),
}).annotate({ identifier: "Channel.Post" })
export interface Post extends Schema.Schema.Type<typeof Post> {}

export const Summary = Schema.Struct({
  channel: Info,
  member: Schema.Boolean,
  notify: Notify,
  unread: Schema.Finite,
  mentions: Schema.Finite,
}).annotate({ identifier: "Channel.Summary" })
export interface Summary extends Schema.Schema.Type<typeof Summary> {}

export const Digest = Schema.Struct({
  id: ID,
  name: Schema.String,
  unread: Schema.Finite,
  mentions: Schema.Finite,
  lastSender: Schema.String,
}).annotate({ identifier: "Channel.Digest" })
export interface Digest extends Schema.Schema.Type<typeof Digest> {}

const Created = ephemeral({ type: "channel.created", schema: { channel: Info } })
const Updated = ephemeral({ type: "channel.updated", schema: { channel: Info } })
const Deleted = ephemeral({ type: "channel.deleted", schema: { channelID: ID } })
const Posted = ephemeral({ type: "channel.posted", schema: { channel: Info, post: Post } })
const Read = ephemeral({
  type: "channel.read",
  schema: { channelID: ID, sessionID: SessionID, cursor: Schema.Finite },
})

export const Event = {
  Created,
  Updated,
  Deleted,
  Posted,
  Read,
  Definitions: inventory(Created, Updated, Deleted, Posted, Read),
}
