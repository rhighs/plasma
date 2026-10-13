import { Enrollment } from "@supercode/remote/enrollment"
import { Effect } from "effect"
import { EOL } from "node:os"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"

/** What this machine is paired to, if anything. Reads local state only. */
const handler = Effect.fn("cli.remote.status")(function* () {
  const found = yield* Enrollment.read.pipe(Effect.option)
  if (found._tag === "None") {
    process.stdout.write(`This machine is not paired${EOL}`)
    return
  }
  process.stdout.write(`machine   ${found.value.name} (${found.value.machineID})${EOL}`)
  process.stdout.write(`control   ${found.value.serverURL}${EOL}`)
  process.stdout.write(`paired    ${new Date(found.value.paired).toISOString()}${EOL}`)
})

export default Runtime.handler(Commands.commands.remote.commands.status, () => handler())
