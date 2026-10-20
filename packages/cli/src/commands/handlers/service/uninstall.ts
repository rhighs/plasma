import { Effect } from "effect"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { Launchd } from "../../../services/launchd"
import { SUPERCODE_CHANNEL } from "../../../version"

export default Runtime.handler(
  Commands.commands.service.commands.uninstall,
  Effect.fn("cli.service.uninstall")(function* () {
    Launchd.uninstall(SUPERCODE_CHANNEL)
  }),
)
