import { Pair } from "@supercode/remote/pair"
import { Effect, Option } from "effect"
import { EOL } from "node:os"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { errorMessage } from "../../../util/error"

/** Machine half of `supercode remote pair`. Explicit and interactive: pairing grants remote access, so it never runs as a side effect. */
const handler = Effect.fn("cli.remote.pair")(function* (
  input: Runtime.Input<typeof Commands.commands.remote.commands.pair>,
) {
  const serverURL = input.server.trim().replace(/\/+$/, "")
  if (!serverURL) return yield* Effect.fail(new Error("A control-plane URL is required"))
  yield* Effect.try({
    try: () => new URL(serverURL),
    catch: () => new Error(`Not a valid URL: ${serverURL}`),
  })

  const enrollment = yield* Pair.pair({
    serverURL,
    name: Option.getOrUndefined(input.name),
    onPrompt: ({ userCode, verificationURL }) =>
      Effect.sync(() => {
        process.stdout.write(`Approve this machine from an app:${EOL}`)
        process.stdout.write(`  ${verificationURL}${EOL}`)
        process.stdout.write(`  code ${userCode}${EOL}`)
        process.stdout.write(`Waiting for approval…${EOL}`)
      }),
  })

  process.stdout.write(`Paired as ${enrollment.name} (${enrollment.machineID}) with ${enrollment.serverURL}${EOL}`)
})

export default Runtime.handler(Commands.commands.remote.commands.pair, (input) =>
  handler(input).pipe(
    Effect.catch((error) =>
      Effect.sync(() => {
        process.stderr.write(errorMessage(error) + EOL)
        process.exitCode = 1
      }),
    ),
  ),
)
