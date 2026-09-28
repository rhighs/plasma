import { EOL } from "node:os"
import { Effect } from "effect"
import { Global } from "@supercode/util/global"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { Skills } from "./store"

export default Runtime.handler(
  Commands.commands.skills.commands.remove,
  Effect.fn("cli.skills.remove")(function* (input) {
    const global = yield* Global.Service
    const dir = yield* Effect.tryPromise(() =>
      Skills.remove({ name: input.name, global: input.global, home: global.home, cwd: process.cwd() }),
    )
    process.stdout.write(`Removed ${input.name} from ${dir}` + EOL)
  }),
)
