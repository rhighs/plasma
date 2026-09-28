import { index, sqliteTable, text } from "drizzle-orm/sqlite-core"
import type { Team } from "@supercode/schema/team"
import { Timestamps } from "../database/schema.sql.js"
import type { SessionSchema } from "../session/schema.js"
import { SessionTable } from "../session/sql.js"

export const TeamTable = sqliteTable(
  "team",
  {
    id: text().$type<Team.ID>().primaryKey(),
    name: text().notNull(),
    lead_session_id: text()
      .$type<SessionSchema.ID>()
      .notNull()
      .references(() => SessionTable.id, { onDelete: "cascade" }),
    members: text({ mode: "json" }).$type<Team.Member[]>().notNull(),
    ...Timestamps,
  },
  (table) => [index("team_lead_idx").on(table.lead_session_id)],
)
