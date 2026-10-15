import { Watch } from "@supercode/core/watch"
import { InvalidRequestError, SessionNotFoundError } from "@supercode/protocol/errors"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"

export const WatchHandler = HttpApiBuilder.group(Api, "server.watch", (handlers) =>
  Effect.gen(function* () {
    const watches = yield* Watch.Service
    return handlers
      .handle(
        "watch.list",
        Effect.fn(function* (ctx) {
          return { data: yield* watches.list(ctx.query.sessionID) }
        }),
      )
      .handle(
        "watch.start",
        Effect.fn(function* (ctx) {
          return {
            data: yield* watches.start(ctx.payload).pipe(
              Effect.catchTag("Session.NotFoundError", (error) =>
                Effect.fail(new SessionNotFoundError({ sessionID: error.sessionID, message: error.message })),
              ),
              Effect.catchTag("Watch.InvalidPatternError", (error) =>
                Effect.fail(new InvalidRequestError({ message: error.message, kind: "watch.pattern" })),
              ),
            ),
          }
        }),
      )
      .handle(
        "watch.stop",
        Effect.fn(function* (ctx) {
          // A watcher the process no longer holds is reported as null, not a failure.
          return { data: (yield* watches.stop(ctx.params.watchID)) ?? null }
        }),
      )
  }),
)
