import { CommandLog } from "@supercode/remote/command-log"
import { Enrollment } from "@supercode/remote/enrollment"
import { Identity } from "@supercode/remote/identity"
import { ConnectorLease } from "@supercode/remote/lease"
import { Link } from "@supercode/remote/link"
import { LocalServer } from "@supercode/remote/local-server"
import { Outbox } from "@supercode/remote/outbox"
import { RelayExecutor } from "@supercode/remote/relay"
import { Service } from "@supercode/client/effect/service"
import { Effect, Option } from "effect"
import { EOL } from "node:os"
import { join } from "node:path"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { ServerConnection } from "../../../services/server-connection"
import { errorMessage } from "../../../util/error"

/**
 * Keeps this machine reachable from the control plane.
 *
 * The connector dials out and stays connected; it never listens. Closing it
 * stops remote access and nothing else — the local server, the sessions and the
 * TUI are untouched, which is the whole point of running this beside them
 * rather than inside them.
 */
const handler = Effect.fn("cli.remote.connect")(function* (
  input: Runtime.Input<typeof Commands.commands.remote.commands.connect>,
) {
  const enrollment = yield* Enrollment.read.pipe(
    Effect.mapError(
      () => new Error("This machine is not paired. Run `supercode remote pair --server <url>` first." + EOL),
    ),
  )
  const server = yield* ServerConnection.resolve({
    server: Option.getOrUndefined(input.server),
    standalone: input.standalone,
  })
  const local = { baseUrl: server.endpoint.url, headers: Service.headers(server.endpoint) }

  // The log lives beside the machine key: same directory, same lifetime.
  const log = yield* CommandLog.make(join(Identity.directory, "commands.db"))
  const outbox = yield* Outbox.make(join(Identity.directory, "outbox.db"))
  const executor = RelayExecutor.make({ ...local, log })
  const key = yield* Identity.loadOrCreate

  process.stdout.write(`Connected to ${enrollment.serverURL} as ${enrollment.name}${EOL}`)
  process.stdout.write(`Serving ${server.endpoint.url}; press ctrl+c to stop${EOL}`)

  // Held for the whole run: a second connector for this machine would share its
  // outbox and trade the socket back and forth, so it is refused instead.
  yield* Effect.acquireRelease(ConnectorLease.acquire(Identity.directory), (held) =>
    Effect.promise(() => held.release()),
  ).pipe(
    Effect.andThen(
      Link.run({
        serverURL: enrollment.serverURL,
      key,
      enrollment,
      snapshot: () => LocalServer.read(local),
      outbox,
      handlers: { onRequest: executor.handle },
      onConnected: (welcome) => Effect.logDebug(`Machine link up (heartbeat ${welcome.heartbeat_ms}ms)`),
        onDisconnected: (close) => Effect.logDebug(`Machine link closed (${close.code})`),
      }),
    ),
    Effect.scoped,
    Effect.ensuring(outbox.close),
    Effect.ensuring(log.close),
    Effect.ensuring(Effect.sync(() => process.stdout.write(`${EOL}Disconnected${EOL}`))),
  )
})

export default Runtime.handler(Commands.commands.remote.commands.connect, (input) =>
  handler(input).pipe(
    Effect.catch((error) =>
      Effect.sync(() => {
        process.stderr.write(errorMessage(error) + EOL)
        process.exitCode = 1
      }),
    ),
  ),
)
