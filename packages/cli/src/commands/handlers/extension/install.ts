import { EOL } from "node:os"
import { Effect, Option } from "effect"
import { Global } from "@supercode/util/global"
import { Extension } from "@supercode/plugin/extension"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { host, root } from "./store"

export default Runtime.handler(
  Commands.commands.extension.commands.install,
  Effect.fn("cli.extension.install")(function* (input) {
    const global = yield* Global.Service
    const man = yield* Effect.tryPromise(async () =>
      Extension.install(
        root(global.data),
        await Extension.resolveSource(input.source, Option.getOrUndefined(input.index)),
        host,
      ),
    )
    process.stdout.write(`Installed ${man.id} ${man.version}` + EOL)
  }),
)
