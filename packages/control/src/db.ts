export * as Database from "./db.js"

import { SQL } from "bun"
import { Context, Effect, Layer, Schema, Scope } from "effect"
import { migrations } from "./migrations.js"

export class DbError extends Schema.TaggedError<DbError>()("ControlDatabaseError", {
  message: Schema.String,
  cause: Schema.optional(Schema.Defect()),
}) {}

export interface MigrationOutcome {
  readonly applied: ReadonlyArray<string>
  readonly schemaVersion: number
}

export interface Probe {
  readonly connected: boolean
  readonly schemaVersion: number
  readonly current: boolean
}

export interface Interface {
  readonly sql: SQL
  /** Applies pending migrations under a transaction-scoped advisory lock. */
  readonly migrate: Effect.Effect<MigrationOutcome, DbError>
  /** Never fails: readiness reports rather than throws. */
  readonly probe: Effect.Effect<Probe>
  readonly close: Effect.Effect<void>
}

const journalTable = "control_migration"
const advisoryLockKey = "supercode_control_migration"
const knownMigrations = new Set(migrations.map((migration) => migration.id))

export class Service extends Context.Service<Service, Interface>()("@supercode/control/Database") {}

function checksum(sql: string) {
  const hasher = new Bun.CryptoHasher("sha256")
  hasher.update(sql)
  return hasher.digest("hex")
}

export function make(url: string): Effect.Effect<Interface, DbError, Scope.Scope> {
  return Effect.gen(function* () {
    const connection = yield* Effect.try({
      try: () => new SQL(url, { max: 8 }),
      catch: (cause) => new DbError({ message: "Could not construct the database client", cause }),
    })

    const migrate = Effect.tryPromise({
      try: () =>
        connection.begin(async (tx) => {
          // Transaction-scoped: released on commit or rollback, so a failed
          // migration never leaves the lock held. A second container starting
          // concurrently waits here, then finds the journal already current.
          await tx.unsafe(`SELECT pg_advisory_xact_lock(hashtext('${advisoryLockKey}'))`)
          await tx.unsafe(
            `CREATE TABLE IF NOT EXISTS ${journalTable} (
               id           text PRIMARY KEY,
               checksum     text NOT NULL,
               applied_at   bigint NOT NULL
             )`,
          )
          const existing = await tx.unsafe(`SELECT id, checksum FROM ${journalTable}`)
          const applied = new Map<string, string>(
            (existing as ReadonlyArray<{ id: string; checksum: string }>).map((row) => [row.id, row.checksum]),
          )

          // A migration this image does not ship was applied by a newer release:
          // rolling this image onto that schema would run code that does not
          // know the columns it is looking at. Refusing here is what makes a
          // rollback safe, and it holds on every boot rather than only during a
          // deployment because it lives in the migration path both use.
          const unknown = [...applied.keys()].filter((id) => !knownMigrations.has(id)).sort()
          if (unknown.length > 0)
            throw new Error(
              `The database records migrations this image does not ship (${unknown.join(", ")}); it was migrated by a newer release. Deploy that release or newer, or restore a backup taken before it.`,
            )

          const ordered = [...migrations].sort((left, right) => left.id.localeCompare(right.id))
          const gaps = ordered
            .slice(0, ordered.findLastIndex((migration) => applied.has(migration.id)) + 1)
            .filter((migration) => !applied.has(migration.id))
            .map((migration) => migration.id)
          if (gaps.length > 0)
            throw new Error(
              `The migration journal is not a prefix of this image's migrations; ${gaps.join(", ")} sort before an applied migration but are not recorded. Restore the journal or a backup taken before the later migration.`,
            )

          const appliedNow: string[] = []
          // Ids are ordered prefixes. Sorting is what guarantees the order, so a
          // migration added out of position cannot run before its prerequisites.
          for (const migration of ordered) {
            const digest = checksum(migration.sql)
            const previous = applied.get(migration.id)
            if (previous !== undefined) {
              if (previous !== digest)
                throw new Error(
                  `Migration ${migration.id} was applied with a different checksum; migrations are immutable once shipped`,
                )
              continue
            }
            await tx.unsafe(migration.sql)
            await tx.unsafe(`INSERT INTO ${journalTable} (id, checksum, applied_at) VALUES ($1, $2, $3)`, [
              migration.id,
              digest,
              Date.now(),
            ])
            appliedNow.push(migration.id)
          }

          return { applied: appliedNow, schemaVersion: applied.size + appliedNow.length }
        }),
      catch: (cause) =>
        new DbError({
          message: cause instanceof Error ? cause.message : "Migration failed",
          cause,
        }),
    })

    // The pool closes when the layer's scope closes. Without this every layer
    // build in a test process leaks its connections and eventually exhausts the
    // server's client slots.
    yield* Effect.addFinalizer(() => Effect.promise(() => connection.close()).pipe(Effect.orDie))

    const probe = Effect.tryPromise({
      try: async (): Promise<Probe> => {
        try {
          const rows = (await connection.unsafe(`SELECT id FROM ${journalTable}`)) as ReadonlyArray<{ id: string }>
          return {
            connected: true,
            schemaVersion: rows.length,
            // Readiness means "the recorded schema is exactly this image's":
            // behind is still migrating, ahead was written by a newer release
            // whose migrations this image does not understand.
            current: rows.length === migrations.length && rows.every((row) => knownMigrations.has(row.id)),
          }
        } catch (cause) {
          // The journal table missing means an unmigrated database, which is
          // reachable; only a real connection failure is unreachable.
          if (isMissingJournal(cause)) return { connected: true, schemaVersion: 0, current: false }
          return { connected: false, schemaVersion: 0, current: false }
        }
      },
      catch: (cause) => new DbError({ message: "Database probe failed", cause }),
    }).pipe(Effect.orDie)

    return {
      sql: connection,
      migrate,
      probe,
      close: Effect.promise(() => connection.close()).pipe(Effect.orDie),
    } satisfies Interface
  })
}

export function layer(url: string) {
  return Layer.effect(Service, make(url))
}

/**
 * Postgres error 42P01 (`undefined_table`) on the journal is an unmigrated
 * database, not an unreachable one. Bun's SQL client surfaces the SQLSTATE as
 * `errno` on the driver error.
 */
function isMissingJournal(cause: unknown) {
  return typeof cause === "object" && cause !== null && (cause as { errno?: unknown }).errno === "42P01"
}

/**
 * Postgres `bigint` arrives as a number, a bigint or a string depending on the
 * driver and magnitude. Every timestamp we store is epoch milliseconds, so one
 * helper normalizes at the boundary instead of every call site guessing.
 */
export function ms(value: unknown): number {
  return typeof value === "number" ? value : Number(value)
}
