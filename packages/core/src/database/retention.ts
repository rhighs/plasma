export * as DatabaseRetention from "./retention.js"

import { Workflow } from "@plasma/schema/workflow"
import { FSUtil } from "@plasma/util/fs-util"
import { makeGlobalNode } from "@plasma/util/effect/app-node"
import { and, desc, inArray, notInArray, sql } from "drizzle-orm"
import { Context, Duration, Effect, Layer, Schedule, Scope } from "effect"
import { Database } from "./database.js"
import { State } from "../state.js"
import { WorkflowRunTable } from "../workflow/sql.js"

export const RETENTION_DAYS = 30
export const KEEP_RECENT_RUNS = 50
export const SIZE_WARNING_MB = 512

const DAY = 24 * 60 * 60 * 1000
const MIB = 1024 * 1024
const TERMINAL: readonly Workflow.Status[] = ["completed", "failed", "cancelled"]

type DB = Database.Interface["db"]

export interface Policy {
  retentionDays: number
  keepRecentRuns: number
  sizeWarningBytes: number
}

export type Editor = {
  configure: (policy: Partial<Policy>) => void
}

export interface Interface extends State.Transformable<Editor> {
  /**
   * Delete finished workflow runs outside the retention window (and their steps through the foreign key
   * cascade), reclaim the freed pages when anything was deleted, and report a database over the size
   * threshold. Runs on startup and hourly.
   */
  readonly maintain: () => Effect.Effect<void>
}

export class Service extends Context.Service<Service, Interface>()("@plasma/DatabaseRetention") {}

export interface PruneOptions {
  readonly days: number
  readonly keepRecent: number
  /** Fixed clock for tests; defaults to now. */
  readonly now?: number
}

export interface SizeReport {
  readonly path: string
  readonly bytes: number
}

/** The `main` database file, or `""` for an in-memory database. */
export const path = Effect.fn("DatabaseRetention.path")(function* (db: DB) {
  const row = yield* db.get(sql`SELECT file FROM pragma_database_list WHERE name = 'main'`)
  return (row as { file?: string } | undefined)?.file ?? ""
})

const foreignKeys = Effect.fnUntraced(function* (db: DB) {
  const row = yield* db.get(sql`PRAGMA foreign_keys`)
  return Number((row as { foreign_keys?: number } | undefined)?.foreign_keys) === 1
})

/**
 * Deleting a run must take its steps with it, so refuse to prune unless this connection enforces
 * foreign keys. The database layer sets the pragma on open; this catches a connection that did not.
 */
const cascades = Effect.fnUntraced(function* (db: DB) {
  if (yield* foreignKeys(db)) return
  yield* db.run(sql`PRAGMA foreign_keys = ON`)
  if (yield* foreignKeys(db)) return
  return yield* Effect.die(new Error("database retention requires PRAGMA foreign_keys = ON"))
})

export const prune = Effect.fn("DatabaseRetention.prune")(function* (db: DB, options: PruneOptions) {
  yield* cascades(db)
  const cutoff = (options.now ?? Date.now()) - options.days * DAY
  // Keep the newest runs regardless of age, so a stale clock or a tiny window still leaves history.
  const recent = db
    .select({ id: WorkflowRunTable.id })
    .from(WorkflowRunTable)
    .orderBy(desc(WorkflowRunTable.time_created))
    .limit(options.keepRecent)
  const deleted = yield* db
    .delete(WorkflowRunTable)
    .where(
      and(
        inArray(WorkflowRunTable.status, [...TERMINAL]),
        sql`coalesce(${WorkflowRunTable.time_completed}, ${WorkflowRunTable.time_updated}) < ${cutoff}`,
        notInArray(WorkflowRunTable.id, recent),
      ),
    )
    .returning({ id: WorkflowRunTable.id })
  return deleted.length
})

/** Checkpoint, VACUUM and checkpoint again. No statement here runs inside a transaction, as VACUUM requires. */
export const compact = Effect.fn("DatabaseRetention.compact")(function* (db: DB) {
  yield* db.run(sql`PRAGMA wal_checkpoint(TRUNCATE)`)
  yield* db.run(sql`VACUUM`)
  yield* db.run(sql`PRAGMA wal_checkpoint(TRUNCATE)`)
})

const sizeOf = Effect.fnUntraced(function* (fs: FSUtil.Interface, file: string) {
  const bytes = yield* fs.stat(file).pipe(
    Effect.map((info) => Number(info.size)),
    Effect.orElseSucceed(() => 0),
  )
  const wal = yield* fs.stat(`${file}-wal`).pipe(
    Effect.map((info) => Number(info.size)),
    Effect.orElseSucceed(() => 0),
  )
  return bytes + wal
})

export const measure = Effect.fn("DatabaseRetention.measure")(function* (fs: FSUtil.Interface, file: string) {
  return { path: file, bytes: yield* sizeOf(fs, file) } satisfies SizeReport
})

export function warning(file: string, bytes: number, policy: Policy) {
  if (bytes <= policy.sizeWarningBytes) return undefined
  return `database ${file} is ${mib(bytes)} MiB, above the ${mib(policy.sizeWarningBytes)} MiB warning threshold; finished workflow runs older than ${
    policy.retentionDays
  } days are deleted with their steps, keeping the ${policy.keepRecentRuns} most recent runs`
}

function mib(bytes: number) {
  return (bytes / MIB).toFixed(1)
}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const { db } = yield* Database.Service
    const fs = yield* FSUtil.Service
    const scope = yield* Scope.Scope
    const state = State.create<Policy, Editor>({
      name: "database-retention",
      initial: () => ({
        retentionDays: RETENTION_DAYS,
        keepRecentRuns: KEEP_RECENT_RUNS,
        sizeWarningBytes: SIZE_WARNING_MB * MIB,
      }),
      editor: (editor) => ({
        configure: (policy) => {
          if (policy.retentionDays !== undefined) editor.retentionDays = policy.retentionDays
          if (policy.keepRecentRuns !== undefined) editor.keepRecentRuns = policy.keepRecentRuns
          if (policy.sizeWarningBytes !== undefined) editor.sizeWarningBytes = policy.sizeWarningBytes
        },
      }),
    })

    const pass = Effect.fnUntraced(function* () {
      const file = yield* path(db)
      if (!file) return
      const policy = state.get()
      const before = yield* measure(fs, file)
      const message = warning(file, before.bytes, policy)
      if (message) yield* Effect.logWarning(message)
      const deleted = yield* prune(db, {
        days: policy.retentionDays,
        keepRecent: policy.keepRecentRuns,
      }).pipe(
        Effect.catchCause((cause) =>
          Effect.logWarning("database retention could not prune workflow runs", { cause }).pipe(Effect.as(0)),
        ),
      )
      if (deleted === 0) return
      yield* compact(db).pipe(
        Effect.catchCause((cause) => Effect.logWarning("database retention could not reclaim space", { cause })),
      )
      const after = yield* measure(fs, file)
      yield* Effect.logInfo("pruned finished workflow runs", {
        runs: deleted,
        before: before.bytes,
        after: after.bytes,
      })
    })

    const maintain = Effect.fn("DatabaseRetention.maintain")(function* () {
      yield* pass().pipe(Effect.catchCause((cause) => Effect.logWarning("database retention failed", { cause })))
    })

    yield* maintain().pipe(Effect.repeat(Schedule.spaced(Duration.hours(1))), Effect.forkIn(scope))

    return Service.of({ transform: state.transform, reload: state.reload, maintain })
  }),
)

export const node = makeGlobalNode({
  service: Service,
  layer,
  deps: [Database.node, FSUtil.node],
})
