import { index, integer, primaryKey, sqliteTable, text, uniqueIndex } from "drizzle-orm/sqlite-core"
import type { Channel } from "@supercode/schema/channel"
import type { SessionSchema } from "../session/schema.js"
import { SessionTable } from "../session/sql.js"

export const ChannelTable = sqliteTable(
  "channel",
  {
    id: text().$type<Channel.ID>().primaryKey(),
    root_session_id: text()
      .$type<SessionSchema.ID>()
      .notNull()
      .references(() => SessionTable.id, { onDelete: "cascade" }),
    name: text().notNull(),
    topic: text(),
    rule: text().$type<Channel.Rule>().notNull(),
    rule_ref: text(),
    created_by: text().notNull(),
    seq: integer().notNull().default(0),
    user_cursor: integer().notNull().default(0),
    time_created: integer().notNull(),
    time_archived: integer(),
  },
  (table) => [uniqueIndex("channel_root_name_idx").on(table.root_session_id, table.name)],
)

export const ChannelMemberTable = sqliteTable(
  "channel_member",
  {
    channel_id: text()
      .$type<Channel.ID>()
      .notNull()
      .references(() => ChannelTable.id, { onDelete: "cascade" }),
    session_id: text()
      .$type<SessionSchema.ID>()
      .notNull()
      .references(() => SessionTable.id, { onDelete: "cascade" }),
    cursor: integer().notNull().default(0),
    notify: text().$type<Channel.Notify>().notNull().default("mentions"),
    time_joined: integer().notNull(),
    time_left: integer(),
  },
  (table) => [
    primaryKey({ columns: [table.channel_id, table.session_id] }),
    index("channel_member_session_idx").on(table.session_id),
  ],
)

export const ChannelPostTable = sqliteTable(
  "channel_post",
  {
    id: text().$type<Channel.PostID>().primaryKey(),
    channel_id: text()
      .$type<Channel.ID>()
      .notNull()
      .references(() => ChannelTable.id, { onDelete: "cascade" }),
    seq: integer().notNull(),
    sender: text().notNull(),
    text: text().notNull(),
    reply_to: text().$type<Channel.PostID>(),
    mentions: text({ mode: "json" }).$type<SessionSchema.ID[]>().notNull(),
    task_id: text(),
    time_created: integer().notNull(),
  },
  (table) => [uniqueIndex("channel_post_seq_idx").on(table.channel_id, table.seq)],
)
