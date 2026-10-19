import { Presentation } from "@supercode/core/presentation"
import { SessionNotFoundError } from "@supercode/protocol/errors"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"

export const PresentationHandler = HttpApiBuilder.group(Api, "server.presentation", (handlers) =>
  Effect.gen(function* () {
    const presentation = yield* Presentation.Service
    return handlers
      .handle(
        "presentation.get",
        Effect.fn(function* (ctx) {
          return {
            data: yield* presentation
              .describe(ctx.params.sessionID)
              .pipe(
                Effect.catchTag("Session.NotFoundError", (error) =>
                  Effect.fail(new SessionNotFoundError({ sessionID: error.sessionID, message: error.message })),
                ),
              ),
          }
        }),
      )
      .handle(
        "presentation.act",
        Effect.fn(function* (ctx) {
          return {
            data: yield* presentation
              .act(ctx.params.sessionID, ctx.payload)
              .pipe(
                Effect.catchTag("Session.NotFoundError", (error) =>
                  Effect.fail(new SessionNotFoundError({ sessionID: error.sessionID, message: error.message })),
                ),
              ),
          }
        }),
      )
  }),
)
