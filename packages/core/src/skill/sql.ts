import { integer, sqliteTable, text } from "drizzle-orm/sqlite-core"
import type { Skill } from "@supercode/schema/skill"
import type { SessionSchema } from "../session/schema.js"

export const SkillUsageTable = sqliteTable("skill_usage", {
  skill_id: text().$type<Skill.ID>().primaryKey(),
  loads: integer().notNull().default(0),
  last_used_at: integer().notNull(),
  last_session_id: text().$type<SessionSchema.ID>().notNull(),
  last_caller: text().$type<Skill.Caller>().notNull(),
})
