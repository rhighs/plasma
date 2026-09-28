import { Provider } from "@supercode/core/provider"
import { ProviderProbe } from "@supercode/core/provider/probe"
import { InvalidRequestError, ProviderNotFoundError } from "@supercode/protocol/errors"
import { Effect } from "effect"
import { HttpClient } from "effect/unstable/http"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { catalogReady, response } from "../location"

export const ProviderHandler = HttpApiBuilder.group(Api, "server.provider", (handlers) =>
  Effect.gen(function* () {
    const http = yield* HttpClient.HttpClient
    return handlers
      .handle(
        "provider.list",
        Effect.fn(function* () {
          yield* catalogReady
          const providers = yield* Provider.Service
          return yield* response(providers.available())
        }),
      )
      .handle(
        "provider.get",
        Effect.fn(function* (ctx) {
          yield* catalogReady
          const providers = yield* Provider.Service
          const provider = yield* providers.get(ctx.params.providerID)
          if (!provider)
            return yield* new ProviderNotFoundError({
              providerID: ctx.params.providerID,
              message: `Provider not found: ${ctx.params.providerID}`,
            })
          return yield* response(Effect.succeed(provider))
        }),
      )
      .handle("provider.probe", (ctx) =>
        ProviderProbe.probe(ctx.payload).pipe(
          Effect.provideService(HttpClient.HttpClient, http),
          Effect.catchTag("ProviderProbe.InvalidURLError", (err) =>
            Effect.fail(new InvalidRequestError({ message: err.message, field: "baseURL" })),
          ),
        ),
      )
  }),
)
