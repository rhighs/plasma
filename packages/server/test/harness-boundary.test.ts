import fs from "node:fs/promises"
import path from "node:path"
import { expect } from "bun:test"
import { Bus } from "@supercode/core/bus"
import { HarnessReadiness } from "@supercode/core/harness/readiness"
import { Harness } from "@supercode/schema/harness"
import { Context, Effect, Layer } from "effect"
import { HttpEffect, HttpRouter, HttpServer } from "effect/unstable/http"
import { tmpdirScoped } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { createEmbeddedRoutes } from "../src/routes"

const launchID = Harness.LaunchID.make("hlaunch_boundary")
const runID = Harness.RunID.make("hrun_boundary")

const readiness = HarnessReadiness.node.replace(
  Layer.succeed(HarnessReadiness.Service, {
    probe: ({ provider }) =>
      Effect.succeed({
        state: "ready",
        protocol: provider === "codex" ? "codex-app-server" : "claude-stream-json",
      } as const),
  } satisfies HarnessReadiness.Interface),
)

it.live("keeps harness launch settings server-local across public configuration routes", () =>
  Effect.gen(function* () {
    const directory = yield* tmpdirScoped()
    const executable = "C:\\private\\harness\\codex.exe"
    const profile = "restricted-operator-profile"
    yield* Effect.promise(() =>
      fs.writeFile(
        path.join(directory.path, "supercode.json"),
        JSON.stringify({
          model: "example/default",
          harness: {
            enabled: true,
            default: "codex",
            providers: {
              codex: { executable, profile },
              claude: { enabled: false, executable: "C:\\private\\harness\\claude.exe", profile: "other-profile" },
            },
          },
        }),
      ),
    )
    const context = yield* Layer.build(
      createEmbeddedRoutes(
        {
          database: { path: ":memory:" },
          models: { fetch: false },
          config: { directory: directory.path, project: false },
          fs: { filewatcher: false },
        },
        [readiness],
      ).pipe(Layer.provide(HttpServer.layerServices)),
    )
    const handler = Context.get(context, HttpRouter.HttpRouter)
      .asHttpEffect()
      .pipe(HttpEffect.toWebHandlerWith(context))
    const headers = { "x-supercode-directory": encodeURIComponent(directory.path) }
    const request = (path: string, init?: RequestInit) =>
      Effect.promise(() => handler(new Request(`http://supercode.local${path}`, { headers, ...init })))
    const json = (response: Response) => Effect.promise<unknown>(() => response.json())

    const global = yield* request("/api/experimental/config/global")
    expect(global.status).toBe(200)
    const globalConfig = yield* json(global)
    expect(globalConfig).toEqual({
      model: "example/default",
      harness: {
        enabled: true,
        default: "codex",
        providers: { codex: {}, claude: { enabled: false } },
      },
    })

    const entries = yield* request("/api/config")
    expect(entries.status).toBe(200)
    const entriesConfig = yield* json(entries)
    expect(JSON.stringify(entriesConfig)).toContain('"providerID":"example"')
    expect(JSON.stringify(entriesConfig)).not.toContain(executable)
    expect(JSON.stringify(entriesConfig)).not.toContain(profile)

    const update = yield* request("/api/experimental/config", {
      method: "PATCH",
      headers: { ...headers, "content-type": "application/json" },
      body: JSON.stringify({
        harness: { providers: { codex: { executable: "client-command", profile: "client-profile" } } },
      }),
    })
    expect(update.status).toBe(400)
    expect(yield* Effect.promise(() => fs.readFile(path.join(directory.path, "supercode.json"), "utf8"))).not.toContain(
      "client-command",
    )
    expect(yield* Effect.promise(() => fs.readFile(path.join(directory.path, "supercode.json"), "utf8"))).not.toContain(
      "client-profile",
    )

    const validUpdate = yield* request("/api/experimental/config", {
      method: "PATCH",
      headers: { ...headers, "content-type": "application/json" },
      body: JSON.stringify({ model: "example/updated" }),
    })
    expect(validUpdate.status).toBe(204)
    const updatedGlobal = yield* request("/api/experimental/config/global")
    expect(updatedGlobal.status).toBe(200)
    expect(yield* json(updatedGlobal)).toMatchObject({
      model: "example/updated",
      harness: { providers: { codex: {} } },
    })
    expect(JSON.stringify(globalConfig)).not.toContain(executable)
    expect(JSON.stringify(globalConfig)).not.toContain(profile)
  }),
)

it.live("honors the harness replay log limit at the HTTP boundary", () =>
  Effect.gen(function* () {
    const directory = yield* tmpdirScoped()
    const context = yield* Layer.build(
      createEmbeddedRoutes(
        {
          database: { path: ":memory:" },
          models: { fetch: false },
          config: {
            directory: directory.path,
            project: false,
            content: JSON.stringify({
              harness: { enabled: true, providers: { codex: { executable: process.execPath } } },
            }),
          },
          fs: { filewatcher: false },
        },
        [readiness],
      ).pipe(Layer.provide(HttpServer.layerServices)),
    )
    const handler = Context.get(context, HttpRouter.HttpRouter)
      .asHttpEffect()
      .pipe(HttpEffect.toWebHandlerWith(context))
    const headers = { "x-supercode-directory": encodeURIComponent(directory.path) }
    const request = (path: string, init?: RequestInit) =>
      Effect.promise(() => handler(new Request(`http://supercode.local${path}`, { headers, ...init })))
    const json = (response: Response) => Effect.promise<unknown>(() => response.json())

    const created = yield* request("/api/harness", {
      method: "POST",
      headers: { ...headers, "content-type": "application/json" },
      body: JSON.stringify({ provider: "codex", location: { directory: directory.path } }),
    })
    expect(created.status).toBe(200)
    const createdBody = (yield* json(created)) as { readonly data: { readonly snapshot: Harness.Snapshot } }
    const sessionID = createdBody.data.snapshot.sessionID
    const bus = Context.get(context, Bus.Service)
    yield* bus.publish(Harness.Event.Launch.Admitted, { sessionID, launchID, provider: "codex" }).pipe(Effect.asVoid)
    yield* bus
      .publish(Harness.Event.Run.Admitted, {
        sessionID,
        launchID,
        runID,
        text: "One durable harness run.",
      })
      .pipe(Effect.asVoid)

    const full = yield* request(`/api/harness/${sessionID}/log`)
    expect(full.status).toBe(200)
    const fullLog = (yield* json(full)) as { readonly data: readonly Harness.LogEntry[] }
    expect(fullLog.data).toHaveLength(3)

    const limited = yield* request(`/api/harness/${sessionID}/log?limit=1`)
    expect(limited.status).toBe(200)
    const limitedLog = (yield* json(limited)) as { readonly data: readonly Harness.LogEntry[] }
    expect(limitedLog.data).toEqual([fullLog.data[0]])
  }),
)
