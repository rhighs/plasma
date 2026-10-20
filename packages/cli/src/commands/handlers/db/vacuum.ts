import { Database, SQLiteError } from "bun:sqlite"
import { Global } from "@supercode/util/global"
import { Effect } from "effect"
import { EOL } from "node:os"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { databasePath } from "../../../database-path"
import { errorMessage } from "../../../util/error"

const handler = Effect.fn("cli.db.vacuum")(function* () {
  const global = yield* Global.Service
  const file = databasePath(global.data)
  if (file === ":memory:" || !(yield* Effect.promise(() => Bun.file(file).exists())))
    return yield* Effect.fail(new Error(`No database at ${file}`))
  const before = yield* size(file)
  const busy = yield* Effect.acquireUseRelease(
    Effect.try({
      try: () => new Database(file, { readwrite: true, create: false }),
      catch: (cause) => cause,
    }),
    (db) =>
      Effect.try({
        try: () => {
          // Every WAL connection keeps a shared lock on the database file, so this exclusive lock fails while a
          // server or TUI has it open, and keeps them out until VACUUM and the checkpoint are done.
          db.run("PRAGMA busy_timeout = 1000")
          db.run("PRAGMA locking_mode = EXCLUSIVE")
          db.run("BEGIN IMMEDIATE")
          db.run("COMMIT")
          db.run("VACUUM")
          db.run("PRAGMA wal_checkpoint(TRUNCATE)")
          return false
        },
        catch: (cause) => cause,
      }).pipe(
        Effect.catchIf(
          (cause) => cause instanceof SQLiteError && cause.code === "SQLITE_BUSY",
          () => Effect.succeed(true),
        ),
      ),
    (db) => Effect.sync(() => db.close()),
  )
  if (busy)
    return yield* Effect.fail(
      new Error(
        "The database is in use by a running server or TUI. Stop the service (supercode service stop), close every TUI, and retry.",
      ),
    )
  process.stdout.write(`Vacuumed ${file}: ${mebibytes(before)} -> ${mebibytes(yield* size(file))}${EOL}`)
})

export default Runtime.handler(Commands.commands.db.commands.vacuum, () =>
  handler().pipe(
    Effect.catch((error) =>
      Effect.sync(() => {
        process.stderr.write(errorMessage(error) + EOL)
        process.exitCode = 1
      }),
    ),
  ),
)

/** The database file plus its WAL. */
function size(file: string) {
  return Effect.promise(async () => {
    const wal = Bun.file(`${file}-wal`)
    return Bun.file(file).size + ((await wal.exists()) ? wal.size : 0)
  })
}

function mebibytes(bytes: number) {
  return `${(bytes / 1024 / 1024).toFixed(1)} MiB`
}
