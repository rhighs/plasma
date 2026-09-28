import { EOL } from "node:os"
import { Effect } from "effect"
import { Global } from "@supercode/util/global"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { Skills } from "./store"

export default Runtime.handler(
  Commands.commands.skills.commands.list,
  Effect.fn("cli.skills.list")(function* (input) {
    const global = yield* Global.Service
    const items = yield* Effect.promise(() =>
      Skills.list({ global: input.global, home: global.home, cwd: process.cwd() }),
    )
    if (!items.length) {
      process.stdout.write("No skills installed" + EOL)
      return
    }
    const width = Math.max(...items.map((item) => item.name.length))
    process.stdout.write(
      items.map((item) => `${item.scope.padEnd(7)}  ${item.name.padEnd(width)}  ${item.dir}`).join(EOL) + EOL,
    )
  }),
)
