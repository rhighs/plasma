import { EOL } from "node:os"
import { Effect } from "effect"
import { Global } from "@supercode/util/global"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { resolveConfigPath } from "../mcp/add"
import { write } from "./add"

export default Runtime.handler(
  Commands.commands.csp.commands.remove,
  Effect.fn("cli.csp.remove")(function* (input) {
    const global = yield* Global.Service
    const file = yield* Effect.promise(() => resolveConfigPath(input.global ? global.config : process.cwd()))
    yield* Effect.promise(() => write(file, input.name, undefined))
    process.stdout.write(`Context provider "${input.name}" removed from ${file}` + EOL)
  }),
)
