import { Model } from "@plasma/core/model"
import { Provider } from "@plasma/core/provider"
import { Config } from "@plasma/core/config"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { catalogReady, response } from "../location"

export const ModelHandler = HttpApiBuilder.group(Api, "server.model", (handlers) =>
  Effect.gen(function* () {
    return handlers
      .handle(
        "model.safeCatalog",
        Effect.fn(function* () {
          yield* catalogReady
          const models = yield* Model.Service
          const providers = yield* Provider.Service
          const config = yield* Config.Service
          const [available, configured, fallback, entries] = yield* Effect.all([
            models.available(),
            providers.available(),
            models.default(),
            config.entries(),
          ])
          const selection = Config.latest(entries, "model")
          const variant =
            selection &&
            fallback &&
            selection.providerID === fallback.model.providerID &&
            selection.model === fallback.model.id &&
            fallback.model.variants.some((item) => item.id === selection.variant)
              ? selection.variant
              : undefined
          return yield* response(
            Effect.succeed({
              providers: configured.map((provider) => ({ id: provider.id, name: provider.name })),
              models: available.map((model) => ({
                id: model.id,
                providerID: model.providerID,
                name: model.name,
                variants: model.variants.map((variant) => variant.id),
                contextWindow: model.limit.context,
              })),
              ...(fallback
                ? {
                    defaultModel: {
                      id: fallback.model.id,
                      providerID: fallback.model.providerID,
                      ...(variant ? { variant } : {}),
                    },
                  }
                : {}),
            }),
          )
        }),
      )
      .handle(
        "model.list",
        Effect.fn(function* () {
          yield* catalogReady
          const models = yield* Model.Service
          return yield* response(models.available())
        }),
      )
      .handle(
        "model.default",
        Effect.fn(function* () {
          yield* catalogReady
          const models = yield* Model.Service
          return yield* response(models.default().pipe(Effect.map((selection) => selection?.model)))
        }),
      )
  }),
)
