import { index, integer, sqliteTable, text } from "drizzle-orm/sqlite-core"
import type { Mailbox } from "@supercode/schema/mailbox"
import type { SessionSchema } from "../session/schema.js"
import { SessionTable } from "../session/sql.js"

export const MailboxTable = sqliteTable(
  "mailbox",
  {
    id: text().$type<Mailbox.ID>().primaryKey(),
    sender: text().notNull(),
    recipient: text()
      .$type<SessionSchema.ID>()
      .notNull()
      .references(() => SessionTable.id, { onDelete: "cascade" }),
    kind: text().$type<Mailbox.Kind>().notNull(),
    text: text().notNull(),
    payload: text({ mode: "json" }).$type<unknown>(),
    reply_to: text().$type<Mailbox.ID>(),
    task_id: text(),
    inbox_id: text(),
    time_created: integer()
      .notNull()
      .$default(() => Date.now()),
    time_read: integer(),
  },
  (table) => [
    index("mailbox_recipient_idx").on(table.recipient, table.time_read),
    index("mailbox_inbox_idx").on(table.inbox_id),
  ],
)
