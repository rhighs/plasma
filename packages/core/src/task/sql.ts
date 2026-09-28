import { index, integer, sqliteTable, text } from "drizzle-orm/sqlite-core"
import type { Task } from "@supercode/schema/task"
import { Timestamps } from "../database/schema.sql.js"
import type { SessionSchema } from "../session/schema.js"
import { SessionTable } from "../session/sql.js"

export const TaskTable = sqliteTable(
  "task",
  {
    id: text().$type<Task.ID>().primaryKey(),
    parent_id: text()
      .$type<SessionSchema.ID>()
      .notNull()
      .references(() => SessionTable.id, { onDelete: "cascade" }),
    session_id: text().$type<SessionSchema.ID>(),
    owner: text(),
    title: text().notNull(),
    description: text(),
    status: text().$type<Task.Status>().notNull(),
    dependencies: text({ mode: "json" }).$type<Task.ID[]>().notNull(),
    agent: text(),
    model: text(),
    background: integer({ mode: "boolean" }).notNull().default(false),
    isolation: text().$type<Task.Isolation>(),
    worktree: text({ mode: "json" }).$type<Task.Worktree>(),
    workflow_run_id: text(),
    workflow_step_id: text(),
    team_id: text(),
    result: text(),
    error: text(),
    ...Timestamps,
    time_started: integer(),
    time_completed: integer(),
  },
  (table) => [
    index("task_parent_idx").on(table.parent_id),
    index("task_session_idx").on(table.session_id),
    index("task_workflow_idx").on(table.workflow_run_id),
    index("task_team_idx").on(table.team_id),
  ],
)
