import { integer, sqliteTable, text } from "drizzle-orm/sqlite-core"
import type { RepoSet } from "@supercode/schema/repo-set"

export const RepoSetTable = sqliteTable("repo_set", {
  id: text().$type<RepoSet.ID>().primaryKey(),
  name: text().notNull(),
  members: text({ mode: "json" }).$type<RepoSet.Member[]>().notNull(),
  time_created: integer()
    .notNull()
    .$default(() => Date.now()),
})

export const RepoTaskTable = sqliteTable("repo_task", {
  id: text().$type<RepoSet.TaskID>().primaryKey(),
  set_id: text().$type<RepoSet.ID>().notNull(),
  name: text().notNull(),
  members: text({ mode: "json" }).$type<RepoSet.TaskMember[]>().notNull(),
  time_created: integer()
    .notNull()
    .$default(() => Date.now()),
})
