import { EOL } from "node:os"
import { Effect } from "effect"
import { Global } from "@supercode/util/global"
import { Extension } from "@supercode/plugin/extension"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { root } from "./store"

export default Runtime.handler(
  Commands.commands.extension.commands.enable,
  Effect.fn("cli.extension.enable")(function* (input) {
    const global = yield* Global.Service
    yield* Effect.tryPromise(() => Extension.setEnabled(root(global.data), input.id, true))
    process.stdout.write(`Enabled ${input.id}` + EOL)
  }),
)
