import path from "node:path"
import { Global } from "@supercode/util/global"
import { Effect, Option } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { ServerInfo } from "../server-info"
import { listThemes } from "../themes"

export const ThemeHandler = HttpApiBuilder.group(Api, "server.theme", (handlers) =>
  Effect.gen(function* () {
    const global = yield* Global.Service
    const info = yield* Effect.serviceOption(ServerInfo.Service)
    const version = Option.getOrUndefined(info)?.app.version
    const host = version && /^\d+\.\d+\.\d+$/.test(version) ? version : "0.0.0"
    return handlers.handle(
      "theme.list",
      Effect.fn("server.theme.list")(function* () {
        const data = yield* Effect.promise(() => listThemes(global.config, path.join(global.data, "extensions"), host))
        return { data }
      }),
    )
  }),
)
