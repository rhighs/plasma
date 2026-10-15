export * as CommandLog from "./command-log.js"

import { Database } from "bun:sqlite"
import { Effect, Schema } from "effect"

/**
 * What the connector has been asked to do, and what came of it.
 *
 * A command that arrives twice must not run twice, and a command that was in
 * flight when the process died must not be reported as failed — it may well
 * have run. So each entry carries an explicit fate:
 *
 * - `pending`  claimed, outcome not yet recorded
 * - `done`     the outcome is known and recorded
 * - `unknown`  claimed by a process that then died; the caller must read state
 *              back rather than assume anything
 *
 * There is no `failed`: a failure the machine reported is a *known* outcome and
 * is recorded as `done` with the error in the payload. `unknown` is reserved
 * for outcomes nobody observed, which is the only case that needs reconciliation.
 */
export const Status = Schema.Literals(["pending", "done", "unknown"]).annotate({
  identifier: "RemoteCommand.Status",
})
export type Status = typeof Status.Type

export interface Entry {
  readonly idem: string
  readonly method: string
  readonly sessionID: string | undefined
  readonly status: Status
  readonly result: string | undefined
  readonly created: number
}

export interface Claim {
  /** True when this call created the entry; false when it found an earlier one. */
  readonly fresh: boolean
  readonly entry: Entry
}

export interface Interface {
  readonly claim: (input: {
    readonly idem: string
    readonly method: string
    readonly sessionID?: string
  }) => Effect.Effect<Claim>
  readonly complete: (idem: string, result: string) => Effect.Effect<void>
  /** Records that this command's outcome was never observed. */
  readonly abandon: (idem: string) => Effect.Effect<void>
  readonly get: (idem: string) => Effect.Effect<Entry | undefined>
  /**
   * Drops entries at or before `now - olderThanMillis`, so the file stays
   * bounded. Inclusive at the cutoff, which makes `prune(0)` mean "everything"
   * rather than "everything except whatever landed in this millisecond".
   */
  readonly prune: (olderThanMillis: number) => Effect.Effect<number>
  readonly close: Effect.Effect<void>
}

const row = (value: {
  idem: string
  method: string
  session_id: string | null
  status: string
  result: string | null
  created_at: number
}): Entry => ({
  idem: value.idem,
  method: value.method,
  sessionID: value.session_id ?? undefined,
  status: value.status as Status,
  result: value.result ?? undefined,
  created: Number(value.created_at),
})

export function make(path: string): Effect.Effect<Interface> {
  return Effect.sync(() => {
    const db = new Database(path)
    db.run("PRAGMA journal_mode = WAL")
    db.run(`
      CREATE TABLE IF NOT EXISTS command_log (
        idem       text PRIMARY KEY,
        method     text NOT NULL,
        session_id text,
        status     text NOT NULL,
        result     text,
        created_at bigint NOT NULL
      )
    `)
    db.run("CREATE INDEX IF NOT EXISTS command_log_created_idx ON command_log (created_at)")

    const read = (idem: string) =>
      db.query("SELECT * FROM command_log WHERE idem = ?").get(idem) as Parameters<typeof row>[0] | null

    const claim: Interface["claim"] = (input) =>
      Effect.sync(() => {
        // The primary key decides, not a preceding read: two claims racing must
        // produce exactly one fresh one.
        const inserted = db.run(
          `INSERT INTO command_log (idem, method, session_id, status, created_at)
           VALUES (?, ?, ?, 'pending', ?)
           ON CONFLICT (idem) DO NOTHING`,
          [input.idem, input.method, input.sessionID ?? null, Date.now()],
        )
        const existing = read(input.idem)
        if (existing === null) throw new Error(`command log lost the entry for ${input.idem}`)
        return { fresh: inserted.changes === 1, entry: row(existing) }
      })

    const complete: Interface["complete"] = (idem, result) =>
      Effect.sync(() => {
        db.run("UPDATE command_log SET status = 'done', result = ? WHERE idem = ?", [result, idem])
      })

    const abandon: Interface["abandon"] = (idem) =>
      Effect.sync(() => {
        db.run("UPDATE command_log SET status = 'unknown' WHERE idem = ? AND status = 'pending'", [idem])
      })

    const get: Interface["get"] = (idem) =>
      Effect.sync(() => {
        const found = read(idem)
        return found === null ? undefined : row(found)
      })

    const prune: Interface["prune"] = (olderThanMillis) =>
      Effect.sync(() => {
        const removed = db.run("DELETE FROM command_log WHERE created_at <= ?", [Date.now() - olderThanMillis])
        return removed.changes
      })

    return { claim, complete, abandon, get, prune, close: Effect.sync(() => db.close()) } satisfies Interface
  })
}

/**
 * Claims, runs, and records. A claim that is not fresh returns the recorded
 * outcome instead of running anything again.
 */
export const once = <A>(
  log: Interface,
  input: { readonly idem: string; readonly method: string; readonly sessionID?: string },
  run: Effect.Effect<A, unknown>,
): Effect.Effect<{ readonly replayed: boolean; readonly result: string | undefined }, unknown> =>
  Effect.gen(function* () {
    const claim = yield* log.claim(input)
    if (!claim.fresh) return { replayed: true, result: claim.entry.result }
    const value = yield* run.pipe(
      Effect.tap((result) => log.complete(input.idem, JSON.stringify(result ?? null))),
      // The outcome was never observed, so it is recorded as such rather than
      // as a failure — the caller reads state back to find out what happened.
      Effect.onError(() => log.abandon(input.idem)),
    )
    return { replayed: false, result: JSON.stringify(value ?? null) }
  })
