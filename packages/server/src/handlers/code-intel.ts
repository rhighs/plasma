import { Bus } from "@supercode/core/bus"
import { FileAccess } from "@supercode/core/file-access"
import { Lsp } from "@supercode/core/lsp"
import { Wiki } from "@supercode/core/wiki"
import { CodeView } from "@supercode/schema/code-view"
import { ConflictError, FileNotFoundError, InvalidRequestError } from "@supercode/protocol/errors"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { catalogReady, response } from "../location"

export const LspHandler = HttpApiBuilder.group(Api, "server.lsp", (handlers) =>
  Effect.gen(function* () {
    return handlers
      .handle("lsp.capabilities", (ctx) =>
        response(
          Effect.gen(function* () {
            yield* catalogReady
            const access = yield* FileAccess.Service
            const lsp = yield* Lsp.Service
            const target = yield* access.resolve({ path: ctx.query.file, kind: "file" }).pipe(Effect.orDie)
            if (target.externalDirectory) return { definition: false, references: false, symbols: false }
            return yield* lsp.capabilities(target.absolute)
          }),
        ),
      )
      .handle("lsp.query", (ctx) =>
        response(
          Effect.gen(function* () {
            yield* catalogReady
            const access = yield* FileAccess.Service
            const lsp = yield* Lsp.Service
            const target = yield* access.resolve({ path: ctx.payload.file, kind: "file" }).pipe(Effect.orDie)
            if (target.externalDirectory)
              return yield* new FileNotFoundError({
                path: ctx.payload.file,
                message: "Path is outside the workspace",
              })
            return yield* lsp.query({ ...ctx.payload, file: target.absolute }).pipe(
              Effect.catchTags({
                "Lsp.StaleError": (err) => new ConflictError({ message: err.message, resource: err.file }),
                "Lsp.FileError": (err) => new FileNotFoundError({ path: err.file, message: err.message }),
              }),
            )
          }),
        ),
      )
  }),
)

export const WikiHandler = HttpApiBuilder.group(Api, "server.wiki", (handlers) =>
  Effect.gen(function* () {
    return handlers
      .handle("wiki.list", () => response(Wiki.list()))
      .handle("wiki.read", (ctx) =>
        response(
          Wiki.read(ctx.query.path).pipe(
            Effect.catchTags({
              "Wiki.InvalidPathError": (err) =>
                new InvalidRequestError({ message: `Invalid wiki path: ${err.path}`, field: "path" }),
              "Wiki.NotFoundError": (err) =>
                new FileNotFoundError({ path: err.path, message: `Wiki page not found: ${err.path}` }),
            }),
          ),
        ),
      )
  }),
)

export const CodeViewHandler = HttpApiBuilder.group(Api, "server.codeview", (handlers) =>
  Effect.gen(function* () {
    return handlers.handle("codeview.ack", (ctx) =>
      response(
        Effect.gen(function* () {
          const bus = yield* Bus.Service
          yield* bus.publish(CodeView.Event.Acked, ctx.payload)
          return { commandID: ctx.payload.commandID }
        }),
      ),
    )
  }),
)
