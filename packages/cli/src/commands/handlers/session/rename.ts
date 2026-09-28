import { Supercode } from "@supercode/client"
import { Service } from "@supercode/client/effect/service"
import { Effect, Option } from "effect"
import { EOL } from "node:os"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { ServerConnection } from "../../../services/server-connection"
import { errorMessage } from "../../../util/error"

const handler = Effect.fn("cli.session.rename")(function* (
  input: Runtime.Input<typeof Commands.commands.session.commands.rename>,
) {
  const title = input.title.trim()
  if (!title) return yield* Effect.fail(new Error("Session title cannot be empty"))
  const server = yield* ServerConnection.resolve({
    server: Option.getOrUndefined(input.server),
    standalone: input.standalone,
  })
  const client = Supercode.make({ baseUrl: server.endpoint.url, headers: Service.headers(server.endpoint) })
  yield* Effect.tryPromise({
    try: (signal) => client.session.update({ sessionID: input.sessionID, title }, { signal }),
    catch: (cause) => cause,
  })
  process.stdout.write(`Session ${input.sessionID} renamed to ${title}${EOL}`)
})

export default Runtime.handler(Commands.commands.session.commands.rename, (input) =>
  handler(input).pipe(
    Effect.catch((error) =>
      Effect.sync(() => {
        process.stderr.write(errorMessage(error) + EOL)
        process.exitCode = 1
      }),
    ),
  ),
)
