import { EOL } from "node:os"
import { Effect } from "effect"
import { Global } from "@supercode/util/global"
import { Extension } from "@supercode/plugin/extension"
import { Commands } from "../../commands"
import { Runtime } from "../../../framework/runtime"
import { root, parsePermissions } from "./store"

export default Runtime.handler(
  Commands.commands.extension.commands.revoke,
  Effect.fn("cli.extension.revoke")(function* (input) {
    const global = yield* Global.Service
    yield* Effect.tryPromise(async () =>
      Extension.revoke(root(global.data), input.id, parsePermissions(input.permissions)),
    )
    process.stdout.write(`Revoked ${input.permissions.join(", ")} for ${input.id}` + EOL)
  }),
)
