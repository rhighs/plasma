export * as WorkflowStore from "./store.js"

import type { Workflow } from "@plasma/schema/workflow"
import { and, eq, inArray } from "drizzle-orm"
import { Effect } from "effect"
import type { Database } from "../database/database.js"
import { WorkflowRunTable, WorkflowStepTable } from "./sql.js"

type RunRow = typeof WorkflowRunTable.$inferSelect
type StepRow = typeof WorkflowStepTable.$inferSelect

export function run(row: RunRow): Workflow.Run {
  return {
    id: row.id,
    sessionID: row.session_id,
    workflow: row.workflow,
    source: row.source,
    ...(row.path ? { path: row.path } : {}),
    ...(row.input !== null ? { input: row.input } : {}),
    ...(row.description ? { description: row.description } : {}),
    ...(row.args !== null ? { args: parse(row.args) } : {}),
    status: row.status,
    ...(row.current_step ? { currentStep: row.current_step } : {}),
    ...(row.reason ? { reason: row.reason } : {}),
    ...(row.result !== null && row.result !== undefined ? { result: row.result } : {}),
    ...(row.error ? { error: row.error } : {}),
    time: {
      created: row.time_created,
      updated: row.time_updated,
      ...(row.time_completed !== null ? { completed: row.time_completed } : {}),
    },
  }
}

export function step(row: StepRow): Workflow.Step {
  return {
    runID: row.run_id,
    id: row.id,
    ...(row.parent_id ? { parentID: row.parent_id } : {}),
    kind: row.kind,
    title: row.title,
    state: row.state,
    attempt: row.attempt,
    ...(row.input !== null && row.input !== undefined ? { input: row.input } : {}),
    ...(row.result !== null && row.result !== undefined ? { result: row.result } : {}),
    ...(row.error ? { error: row.error } : {}),
    ...(row.task_id ? { taskID: row.task_id } : {}),
    ...(row.ordinal !== null ? { index: row.ordinal } : {}),
    ...(row.phase ? { phase: row.phase } : {}),
    ...(row.agent ? { agent: row.agent } : {}),
    ...(row.model ? { model: row.model } : {}),
    ...(row.isolation ? { isolation: row.isolation } : {}),
    ...(row.tool_calls !== null ? { toolCalls: row.tool_calls } : {}),
    ...(row.last_progress_at !== null ? { lastProgressAt: row.last_progress_at } : {}),
    ...(row.cached ? { cached: true } : {}),
    ...(row.attempt_reason ? { attemptReason: row.attempt_reason } : {}),
    ...(row.skipped ? { skipped: true } : {}),
    time: {
      created: row.time_created,
      updated: row.time_updated,
      ...(row.time_started !== null ? { started: row.time_started } : {}),
      ...(row.time_completed !== null ? { completed: row.time_completed } : {}),
    },
  }
}

/**
 * Reason a restart sweep writes on the runs it pauses, so boot recovery can tell them from runs a user paused.
 */
export const RESTART_REASON = "The server restarted while the workflow ran"

/**
 * Stops every run the previous process left in flight: runs pause with a reason and in-flight steps become
 * interrupted, so resuming replays completed steps and runs the interrupted ones again.
 */
export const interruptAll = (db: Database.Interface["db"]) =>
  Effect.gen(function* () {
    const now = Date.now()
    yield* db
      .update(WorkflowStepTable)
      .set({ state: "interrupted", time_updated: now })
      .where(
        and(
          inArray(WorkflowStepTable.state, ["running", "waiting"]),
          inArray(
            WorkflowStepTable.run_id,
            db
              .select({ id: WorkflowRunTable.id })
              .from(WorkflowRunTable)
              .where(inArray(WorkflowRunTable.status, ["queued", "running", "waiting"])),
          ),
        ),
      )
      .run()
    yield* db
      .update(WorkflowRunTable)
      .set({ status: "paused", reason: RESTART_REASON, time_updated: now })
      .where(inArray(WorkflowRunTable.status, ["queued", "running", "waiting"]))
      .run()
  }).pipe(Effect.orDie)

/** Runs a restart sweep paused, so boot recovery continues them instead of losing the work. */
export const pausedByRestart = (db: Database.Interface["db"]) =>
  db
    .select({ id: WorkflowRunTable.id })
    .from(WorkflowRunTable)
    .where(and(eq(WorkflowRunTable.status, "paused"), eq(WorkflowRunTable.reason, RESTART_REASON)))
    .all()
    .pipe(Effect.orDie)

export const byID = (db: Database.Interface["db"], id: Workflow.RunID) =>
  db.select().from(WorkflowRunTable).where(eq(WorkflowRunTable.id, id)).get().pipe(Effect.orDie)

function parse(text: string) {
  const value: unknown = JSON.parse(text)
  return value
}
