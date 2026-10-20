import path from "node:path"
import { Extension } from "@supercode/plugin/extension"
import { InvalidRequestError } from "@supercode/protocol/errors"
import { Global } from "@supercode/util/global"
import { Effect, Option } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { changeExtension, listExtensions } from "../extensions"
import { ServerInfo } from "../server-info"

export const ExtensionHandler = HttpApiBuilder.group(Api, "server.extension", (handlers) =>
  Effect.gen(function* () {
    const global = yield* Global.Service
    const info = yield* Effect.serviceOption(ServerInfo.Service)
    const version = Option.getOrUndefined(info)?.app.version
    const host = version && /^\d+\.\d+\.\d+$/.test(version) ? version : "0.0.0"
    const root = path.join(global.data, "extensions")
    const change = (id: string, fn: () => Promise<unknown>) =>
      Effect.tryPromise({
        try: () => changeExtension(root, host, id, fn),
        catch: (err) =>
          new InvalidRequestError({ message: err instanceof Error ? err.message : String(err), field: "id" }),
      }).pipe(Effect.map((data) => ({ data })))
    return handlers
      .handle(
        "extension.list",
        Effect.fn("server.extension.list")(function* () {
          return { data: yield* Effect.promise(() => listExtensions(root, host)) }
        }),
      )
      .handle("extension.enabled", (ctx) =>
        change(ctx.params.id, () => Extension.setEnabled(root, ctx.params.id, ctx.payload.enabled)),
      )
      .handle("extension.grant", (ctx) =>
        change(ctx.params.id, () => Extension.grant(root, ctx.params.id, ctx.payload.permissions)),
      )
      .handle("extension.revoke", (ctx) =>
        change(ctx.params.id, () => Extension.revoke(root, ctx.params.id, ctx.payload.permissions)),
      )
      .handle("extension.uninstall", (ctx) =>
        Effect.tryPromise({
          try: () => Extension.uninstall(root, ctx.params.id),
          catch: (err) =>
            new InvalidRequestError({ message: err instanceof Error ? err.message : String(err), field: "id" }),
        }).pipe(Effect.map(() => ({ data: { id: ctx.params.id } }))),
      )
  }),
)
