import { EOL } from "os"
import { Effect } from "effect"
import { Global } from "@plasma/util/global"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { Launchd } from "../../../services/launchd"
import { selfCommand } from "../../../util/process"
import { PLASMA_CHANNEL } from "../../../version"
import path from "path"

export default Runtime.handler(
  Commands.commands.service.commands.install,
  Effect.fn("cli.service.install")(function* () {
    const global = yield* Global.Service
    const file = Launchd.install({
      channel: PLASMA_CHANNEL,
      command: [...selfCommand(), "serve", "--service"],
      log: path.join(global.log, "service.log"),
    })
    process.stdout.write(file + EOL)
  }),
)
