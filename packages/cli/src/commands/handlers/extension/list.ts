import { EOL } from "node:os"
import { Effect, Option } from "effect"
import { Global } from "@supercode/util/global"
import { Extension } from "@supercode/plugin/extension"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { host, root } from "./store"

export default Runtime.handler(
  Commands.commands.extension.commands.list,
  Effect.fn("cli.extension.list")(function* (input) {
    const global = yield* Global.Service
    const index = Option.getOrUndefined(input.index)
    const rows = yield* Effect.tryPromise(async () =>
      index
        ? (await Extension.readIndex(index)).map(
            (e) => `available  ${e.manifest.id}  ${e.manifest.version}  ${e.manifest.permissions.join(",")}`,
          )
        : (await Extension.list(root(global.data), host)).map(
            (e) =>
              `${e.status.padEnd(12)}${e.manifest.id}  ${e.manifest.version}  granted=${e.grants.join(",")}  requests=${e.manifest.permissions.join(",")}`,
          ),
    )
    process.stdout.write((rows.length ? rows.join(EOL) : "No extensions") + EOL)
  }),
)
