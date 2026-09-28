import { Config } from "@supercode/core/config"
import { ConfigProviderPlugin } from "@supercode/core/config/plugin/provider"
import { Model } from "@supercode/core/model"
import { Plugin } from "@supercode/core/plugin"
import { PluginHost } from "@supercode/core/plugin/host"
import { make } from "@supercode/core/plugin/provider/discovery"
import { Provider } from "@supercode/core/provider"
import { Document, Info } from "@supercode/schema/config"
import { describe, expect } from "bun:test"
import { Duration, Effect, Schedule, Schema } from "effect"
import { HttpClient, HttpClientResponse } from "effect/unstable/http"
import { testEffect } from "../lib/effect"
import { PluginTestLayer } from "./fixture"

const it = testEffect(PluginTestLayer)
const decode = Schema.decodeUnknownSync(Info)

const activate = Effect.fn(function* (
  providers: Record<string, unknown>,
  interval: Duration.Input = "1 hour",
  http?: HttpClient.HttpClient,
) {
  const host = yield* PluginHost.make(yield* Plugin.Service)
  const config = Config.testLayer([new Document({ type: "document", info: decode({ providers }) })])
  yield* ConfigProviderPlugin.Plugin.effect(host).pipe(Effect.provide(config))
  const plugin = make(interval).effect(host).pipe(Effect.provide(config))
  yield* http ? plugin.pipe(Effect.provideService(HttpClient.HttpClient, http)) : plugin
})

const eventually = <A>(effect: Effect.Effect<A>, predicate: (value: A) => boolean, remaining = 200) =>
  effect.pipe(Effect.filterOrFail(predicate), Effect.retry({ times: remaining, schedule: Schedule.spaced("5 millis") }))

const serve = (respond: () => Response) =>
  Effect.acquireRelease(
    Effect.sync(() => {
      const requests: Array<{ authorization: string | null }> = []
      const server = Bun.serve({
        port: 0,
        fetch: (request) => {
          requests.push({ authorization: request.headers.get("authorization") })
          return new URL(request.url).pathname === "/v1/models" ? respond() : new Response(null, { status: 404 })
        },
      })
      return { requests, server, baseURL: `${server.url.origin}/v1` }
    }),
    ({ server }) => Effect.promise(() => server.stop(true)),
  )

const openAICompatible = "@supercode/ai/providers/openai-compatible"

describe("ProviderDiscoveryPlugin", () => {
  it.live("adds the models a loopback OpenAI-compatible server lists to its configured provider", () =>
    Effect.gen(function* () {
      const local = yield* serve(() =>
        Response.json({
          object: "list",
          data: [
            { id: "declared", object: "model", context_length: 1 },
            { id: "qwen3-coder", object: "model", context_length: 65_536 },
            { id: "tiny", object: "model" },
          ],
        }),
      )
      yield* activate({
        local: {
          package: openAICompatible,
          settings: { baseURL: local.baseURL, apiKey: "secret" },
          models: { declared: { name: "Declared" } },
        },
      })
      const models = yield* Model.Service
      const providerID = Provider.ID.make("local")

      expect(local.requests).toEqual([{ authorization: "Bearer secret" }])
      expect((yield* Provider.Service.use((providers) => providers.available())).map((item) => item.id)).toContain(
        providerID,
      )
      expect(yield* models.get(providerID, Model.ID.make("qwen3-coder"))).toMatchObject({
        modelID: "qwen3-coder",
        name: "qwen3-coder",
        capabilities: { tools: true, input: ["text"], output: ["text"] },
        limit: { context: 65_536 },
      })
      expect(yield* models.get(providerID, Model.ID.make("tiny"))).toMatchObject({ name: "tiny" })
      const declared = yield* models.get(providerID, Model.ID.make("declared"))
      expect(declared?.name).toBe("Declared")
      expect(declared?.limit.context).not.toBe(1)
    }),
  )

  it.live("probes non-loopback endpoints only on opt-in and never when discovery is disabled", () =>
    Effect.gen(function* () {
      const urls: string[] = []
      const http = HttpClient.make((request) =>
        Effect.sync(() => {
          urls.push(request.url)
          return HttpClientResponse.fromWeb(request, Response.json({ data: [{ id: "listed" }] }))
        }),
      )
      yield* activate(
        {
          remote: { package: openAICompatible, settings: { baseURL: "https://gateway.example.test/v1" } },
          optin: { package: openAICompatible, settings: { baseURL: "https://opt-in.example.test/v1", discover: true } },
          disabled: {
            package: `aisdk:@ai-sdk/openai-compatible`,
            settings: { baseURL: "http://127.0.0.1:1/v1", discover: false },
          },
        },
        "1 hour",
        http,
      )
      expect(urls).toEqual(["https://opt-in.example.test/v1/models"])
      const models = yield* Model.Service
      const get = (providerID: string) => models.get(Provider.ID.make(providerID), Model.ID.make("listed"))
      expect(yield* get("optin")).toMatchObject({ modelID: "listed", name: "listed" })
      expect(yield* get("remote")).toBeUndefined()
      expect(yield* get("disabled")).toBeUndefined()
    }),
  )

  it.live("refreshes the list and keeps the last one through failures", () =>
    Effect.gen(function* () {
      const state = { failing: false, models: [{ id: "first" }] }
      const local = yield* serve(() =>
        state.failing ? new Response(null, { status: 503 }) : Response.json({ data: state.models }),
      )
      yield* activate({ local: { package: openAICompatible, settings: { baseURL: local.baseURL } } }, "5 millis")
      const models = yield* Model.Service
      const get = (id: string) => models.get(Provider.ID.make("local"), Model.ID.make(id))
      expect(yield* get("first")).toBeDefined()

      state.models = [{ id: "second" }]
      yield* eventually(get("second"), (model) => model !== undefined)
      expect(yield* get("first")).toBeUndefined()
      state.failing = true
      const requests = local.requests.length
      yield* eventually(
        Effect.sync(() => local.requests.length),
        (count) => count > requests + 2,
      )
      expect(yield* get("second")).toBeDefined()
    }),
  )

  it.live("keeps configured models when the endpoint fails", () =>
    Effect.gen(function* () {
      const local = yield* serve(() => new Response("unavailable", { status: 503 }))
      yield* activate({
        local: { package: openAICompatible, settings: { baseURL: local.baseURL }, models: { declared: {} } },
      })
      expect(local.requests).toHaveLength(1)
      expect(
        yield* Model.Service.use((models) => models.get(Provider.ID.make("local"), Model.ID.make("declared"))),
      ).toBeDefined()
    }),
  )
})
