import { Enrollment } from "@supercode/remote/enrollment"
import { Effect } from "effect"
import { EOL } from "node:os"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"

/**
 * Forgets the pairing locally. This is the machine's half of unpairing: it
 * stops the connector from reconnecting, but the account must still revoke the
 * machine from an app, because a local file cannot prove anything to the
 * control plane.
 */
const handler = Effect.fn("cli.remote.unpair")(function* () {
  const found = yield* Enrollment.read.pipe(Effect.option)
  if (found._tag === "None") {
    process.stdout.write(`This machine is not paired${EOL}`)
    return
  }
  yield* Enrollment.remove
  process.stdout.write(`Forgot the pairing with ${found.value.serverURL}${EOL}`)
  process.stdout.write(`Revoke ${found.value.machineID} from an app to finish unpairing${EOL}`)
})

export default Runtime.handler(Commands.commands.remote.commands.unpair, () => handler())
