import { expect } from "bun:test"
import { Effect } from "effect"
import { Model } from "@supercode/core/model"
import { Plugin } from "@supercode/core/plugin"
import { PluginHost } from "@supercode/core/plugin/host"
import { PluginPromise } from "@supercode/core/plugin/promise"
import { Provider } from "@supercode/core/provider"
import { testEffect } from "../lib/effect"
import { PluginTestLayer } from "./fixture"

const it = testEffect(PluginTestLayer)

it.effect("projects only safe provider and model metadata through the plugin host", () =>
  Effect.gen(function* () {
    const providers = yield* Provider.Service
    const models = yield* Model.Service
    const plugins = yield* Plugin.Service
    yield* providers.transform((editor) => {
      editor.add({
        info: {
          ...Provider.Info.empty(Provider.ID.make("fixture")),
          name: "Fixture",
          headers: { authorization: "secret-provider-header" },
          settings: { apiKey: "secret-provider-key" },
        },
        models: [
          {
            ...Model.Info.default(Provider.ID.make("fixture"), Model.ID.make("chat")),
            name: "Chat",
            headers: { authorization: "secret-model-header" },
            settings: { apiKey: "secret-model-key" },
            variants: [{ id: Model.VariantID.make("deep"), settings: { apiKey: "secret-variant-key" } }],
          },
        ],
      })
    })
    yield* models.transform((editor) => editor.default.set(Provider.ID.make("fixture"), Model.ID.make("chat")))
    const host = yield* PluginHost.make(plugins)
    const catalog = yield* host.model.safeCatalog()
    expect(catalog.data).toEqual({
      providers: [{ id: Provider.ID.make("fixture"), name: "Fixture" }],
      models: [
        {
          id: Model.ID.make("chat"),
          providerID: Provider.ID.make("fixture"),
          name: "Chat",
          variants: [Model.VariantID.make("deep")],
          contextWindow: 200_000,
        },
      ],
      defaultModel: { id: Model.ID.make("chat"), providerID: Provider.ID.make("fixture") },
    })
    expect(JSON.stringify(catalog)).not.toContain("secret-")
  }),
)

it.effect("exposes the safe catalog to Promise plugins through the generated endpoint adapter", () =>
  Effect.gen(function* () {
    const plugins = yield* Plugin.Service
    yield* PluginPromise.fromPromise({
      id: "safe-catalog-promise",
      async setup(context) {
        const catalog = await context.model.safeCatalog()
        expect(catalog.data).toEqual({ providers: [], models: [] })
      },
    }).effect(yield* PluginHost.make(plugins))
  }),
)
