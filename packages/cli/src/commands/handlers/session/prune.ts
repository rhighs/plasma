import { Supercode, type SessionInfo } from "@supercode/client"
import { Service } from "@supercode/client/effect/service"
import { Effect, Option } from "effect"
import { EOL } from "node:os"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { ServerConnection } from "../../../services/server-connection"
import { errorMessage } from "../../../util/error"

const PAGE = 100
const DAY = 24 * 60 * 60 * 1000

const handler = Effect.fn("cli.session.prune")(function* (
  input: Runtime.Input<typeof Commands.commands.session.commands.prune>,
) {
  const server = yield* ServerConnection.resolve({
    server: Option.getOrUndefined(input.server),
    standalone: input.standalone,
  })
  const client = Supercode.make({ baseUrl: server.endpoint.url, headers: Service.headers(server.endpoint) })
  const cutoff = Date.now() - input.olderThan * DAY
  // Root sessions come oldest first by last update, so the first recent one ends the scan.
  const stale = (cursor?: string): Effect.Effect<SessionInfo[], unknown> =>
    Effect.gen(function* () {
      const page = yield* Effect.tryPromise({
        try: (signal) =>
          client.session.list(cursor ? { cursor, limit: PAGE } : { parentID: null, order: "asc", limit: PAGE }, {
            signal,
          }),
        catch: (cause) => cause,
      })
      const old = page.data.filter((session) => session.time.updated < cutoff)
      if (old.length < PAGE || !page.cursor.next) return old
      return [...old, ...(yield* stale(page.cursor.next))]
    })
  const sessions = (yield* stale()).filter((session) => !input.archived || session.time.archived !== undefined)

  yield* Effect.forEach(
    sessions,
    (session) =>
      Effect.gen(function* () {
        if (!input.dryRun)
          yield* Effect.tryPromise({
            try: (signal) => client.session.remove({ sessionID: session.id }, { signal }),
            catch: (cause) => cause,
          })
        process.stdout.write(
          [
            session.id,
            (session.title ?? "Untitled session").replace(/[\r\n\t]/g, " "),
            new Date(session.time.updated).toLocaleString(),
          ].join("\t") + EOL,
        )
      }),
    { discard: true },
  )
  const count = `${sessions.length} session${sessions.length === 1 ? "" : "s"}`
  if (input.dryRun) {
    process.stdout.write(`Would delete ${count} (dry run)${EOL}`)
    return
  }
  process.stdout.write(`Deleted ${count}${EOL}`)
  if (sessions.length)
    process.stdout.write(
      `Run \`supercode db vacuum\` with the service stopped to return the freed space to disk.${EOL}`,
    )
})

export default Runtime.handler(Commands.commands.session.commands.prune, (input) =>
  handler(input).pipe(
    Effect.catch((error) =>
      Effect.sync(() => {
        process.stderr.write(errorMessage(error) + EOL)
        process.exitCode = 1
      }),
    ),
  ),
)
