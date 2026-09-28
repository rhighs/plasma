import { expect } from "bun:test"
import { SdkPlugins } from "@supercode/core/plugin/sdk"
import { define } from "@supercode/plugin/effect/plugin"
import { Plugin } from "@supercode/core/plugin"
import { ServiceUnavailableError } from "@supercode/protocol/errors"
import { Context, Deferred, Effect, Fiber, Layer } from "effect"
import { TestClock } from "effect/testing"
import { HttpEffect, HttpRouter, HttpServer } from "effect/unstable/http"
import { tmpdirScoped } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { catalogReady } from "../src/location"
import { createRoutes } from "../src/routes"

it.live(
  "catalog reads wait for plugin activation instead of serving a partial catalog",
  () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped("supercode-provider-endpoints-")
      const context = yield* Layer.build(
        createRoutes({
          password: "secret",
          database: { path: ":memory:" },
          models: { fetch: false },
          fs: { filewatcher: false },
          config: {
            directory: tmp.path,
            project: false,
            content: JSON.stringify({
              providers: {
                custom: {
                  name: "Configured Custom Provider",
                  package: "@supercode/ai/providers/openai-compatible",
                  settings: { apiKey: "secret" },
                  models: { chat: {} },
                },
              },
            }),
          },
        }).pipe(Layer.provide(HttpServer.layerServices)),
      )
      const sdk = Context.get(context, SdkPlugins.Service)
      const slow = Effect.fnUntraced(function* (id: string) {
        const started = yield* Deferred.make<void>()
        const release = yield* Deferred.make<void>()
        yield* sdk.register(
          define({
            id,
            effect: () =>
              Effect.gen(function* () {
                yield* Deferred.succeed(started, undefined)
                yield* Deferred.await(release)
              }),
          }),
        )
        return { started: Deferred.await(started), release: Deferred.succeed(release, undefined) }
      })
      const handler = Context.get(context, HttpRouter.HttpRouter)
        .asHttpEffect()
        .pipe(HttpEffect.toWebHandlerWith(context))
      const read = (route: string) =>
        Effect.promise(async (signal) => {
          const url = new URL(route, "http://supercode.local")
          url.searchParams.set("location[directory]", tmp.path)
          const response = await handler(
            new Request(url, { headers: { authorization: `Basic ${btoa("supercode:secret")}` }, signal }),
          )
          return { status: response.status, body: await response.json() }
        })
      const catalog = ["/api/provider", "/api/provider/custom", "/api/model", "/api/agent", "/api/command"]

      // Config providers activate after SDK plugins, so a read answered before activation settles would lack them.
      const initial = yield* slow("slow-initial")
      const cold = yield* Effect.forEach(catalog, (route) => read(route).pipe(Effect.forkScoped))
      yield* initial.started
      yield* Effect.sleep("200 millis")
      expect(cold.map((fiber) => fiber.pollUnsafe())).toEqual(catalog.map(() => undefined))
      yield* initial.release
      const [providers, provider, models, agents, commands] = yield* Fiber.joinAll(cold)
      expect(providers).toMatchObject({
        status: 200,
        body: { data: expect.arrayContaining([expect.objectContaining({ id: "custom" })]) },
      })
      expect(provider).toMatchObject({ status: 200, body: { data: { id: "custom" } } })
      expect(models).toMatchObject({
        status: 200,
        body: { data: expect.arrayContaining([expect.objectContaining({ providerID: "custom", id: "chat" })]) },
      })
      expect(agents.status).toBe(200)
      expect(commands.status).toBe(200)

      // A reload restarts the plugins after the inserted one, so its intermediate catalog lacks them as well.
      const reload = yield* slow("slow-reload")
      yield* reload.started
      const warm = yield* read("/api/provider").pipe(Effect.forkScoped)
      yield* Effect.sleep("200 millis")
      expect(warm.pollUnsafe()).toBeUndefined()
      yield* reload.release
      expect(yield* Fiber.join(warm)).toMatchObject({
        status: 200,
        body: { data: expect.arrayContaining([expect.objectContaining({ id: "custom" })]) },
      })
    }),
  15_000,
)

it.effect("reports an unavailable catalog when plugin activation does not settle", () =>
  Effect.gen(function* () {
    const read = yield* catalogReady.pipe(Effect.flip, Effect.forkChild({ startImmediately: true }))
    yield* TestClock.adjust("9 seconds")
    expect(read.pollUnsafe()).toBeUndefined()
    yield* TestClock.adjust("1 second")
    expect(yield* Fiber.join(read)).toBeInstanceOf(ServiceUnavailableError)
  }).pipe(Effect.provide(Layer.mock(Plugin.Service, { awaitActivation: Effect.never }))),
)
