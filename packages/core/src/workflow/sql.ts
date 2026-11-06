import { index, integer, primaryKey, sqliteTable, text } from "drizzle-orm/sqlite-core"
import type { Workflow } from "@plasma/schema/workflow"
import { Timestamps } from "../database/schema.sql.js"
import type { SessionSchema } from "../session/schema.js"
import { SessionTable } from "../session/sql.js"

export const WorkflowRunTable = sqliteTable(
  "workflow_run",
  {
    id: text().$type<Workflow.RunID>().primaryKey(),
    session_id: text()
      .$type<SessionSchema.ID>()
      .notNull()
      .references(() => SessionTable.id, { onDelete: "cascade" }),
    workflow: text().notNull(),
    source: text().$type<Workflow.Source>().notNull(),
    path: text(),
    input: text(),
    description: text(),
    /** The run's `args` as JSON text, so a JSON `null` stays distinct from no args. */
    args: text(),
    status: text().$type<Workflow.Status>().notNull(),
    current_step: text(),
    reason: text(),
    result: text({ mode: "json" }).$type<unknown>(),
    error: text(),
    ...Timestamps,
    time_completed: integer(),
  },
  (table) => [
    index("workflow_run_session_idx").on(table.session_id),
    index("workflow_run_status_idx").on(table.status),
  ],
)

export const WorkflowStepTable = sqliteTable(
  "workflow_step",
  {
    run_id: text()
      .$type<Workflow.RunID>()
      .notNull()
      .references(() => WorkflowRunTable.id, { onDelete: "cascade" }),
    id: text().notNull(),
    parent_id: text(),
    kind: text().$type<Workflow.StepKind>().notNull(),
    title: text().notNull(),
    state: text().$type<Workflow.StepState>().notNull(),
    attempt: integer().notNull(),
    fingerprint: text().notNull(),
    input: text({ mode: "json" }).$type<unknown>(),
    result: text({ mode: "json" }).$type<unknown>(),
    error: text(),
    task_id: text(),
    ordinal: integer(),
    phase: text(),
    agent: text(),
    model: text(),
    isolation: text().$type<"worktree">(),
    tool_calls: integer(),
    last_progress_at: integer(),
    cached: integer({ mode: "boolean" }),
    attempt_reason: text().$type<Workflow.AttemptReason>(),
    skipped: integer({ mode: "boolean" }),
    ...Timestamps,
    time_started: integer(),
    time_completed: integer(),
  },
  (table) => [primaryKey({ columns: [table.run_id, table.id] })],
)
