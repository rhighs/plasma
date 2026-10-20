import fs from "node:fs/promises"
import path from "node:path"
import { expect } from "bun:test"
import { HarnessReadiness } from "@supercode/core/harness/readiness"
import { Harness } from "@supercode/schema/harness"
import { HarnessDetail, HarnessPublicConfig } from "@supercode/protocol/groups/harness"
import { SessionsResponse } from "@supercode/protocol/groups/session"
import { Context, Effect, Layer, Schema } from "effect"
import { HttpEffect, HttpRouter, HttpServer } from "effect/unstable/http"
import { tmpdirScoped } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { createEmbeddedRoutes } from "../src/routes"

const Capabilities = Schema.Struct({ data: Schema.Array(Harness.CapabilitySnapshot) })
const Config = Schema.Struct({ data: HarnessPublicConfig })
const Detail = Schema.Struct({ data: HarnessDetail })
const Snapshot = Schema.Struct({ data: Harness.Snapshot })
const Log = Schema.Struct({ data: Schema.Array(Harness.LogEntry) })
const ListedSessions = Schema.toEncoded(SessionsResponse)

const readiness = HarnessReadiness.node.replace(
  Layer.succeed(HarnessReadiness.Service, {
    probe: ({ provider }) =>
      Effect.succeed({
        state: "ready",
        protocol: provider === "codex" ? "codex-app-server" : "claude-stream-json",
      } as const),
  } satisfies HarnessReadiness.Interface),
)

it.live("serves the server-owned harness create and reconciliation contract", () =>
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
              harness: {
                enabled: true,
                default: "codex",
                providers: {
                  codex: { executable: process.execPath, profile: directory.path },
                  claude: { enabled: false, executable: "C:\\server-only\\claude", profile: directory.path },
                },
              },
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
      Effect.promise(() => handler(new Request(`http://supercode.local${path}`, init)))
    const json = (response: Response) => Effect.promise<unknown>(() => response.json())

    const capabilitiesResponse = yield* request("/api/harness/capability", { headers })
    expect(capabilitiesResponse.status).toBe(200)
    const capabilities = Schema.decodeUnknownSync(Capabilities)(yield* json(capabilitiesResponse))
    expect(capabilities.data).toEqual([
      {
        provider: "codex",
        readiness: { state: "ready", protocol: "codex-app-server" },
        lifecycle: "ready",
        actions: { submit: false, interrupt: false, respond: false, recover: false, retry: false, newRun: true },
      },
      {
        provider: "claude",
        readiness: { state: "unavailable" },
        lifecycle: "ready",
        actions: { submit: false, interrupt: false, respond: false, recover: false, retry: false, newRun: false },
      },
    ])

    const configResponse = yield* request("/api/harness/config", { headers })
    expect(configResponse.status).toBe(200)
    const config = Schema.decodeUnknownSync(Config)(yield* json(configResponse))
    expect(config.data).toEqual({
      enabled: true,
      default: "codex",
      providers: { codex: { enabled: true }, claude: { enabled: false } },
    })
    expect(JSON.stringify(config.data)).not.toContain("server-only")
    expect(JSON.stringify(config.data)).not.toContain("profile")

    const workspaceResponse = yield* request("/api/harness", {
      method: "POST",
      headers: { ...headers, "content-type": "application/json" },
      body: JSON.stringify({
        provider: "codex",
        location: { directory: directory.path, workspaceID: "wrk_remote" },
      }),
    })
    expect(workspaceResponse.status).toBe(400)
    expect(yield* json(workspaceResponse)).toMatchObject({ _tag: "InvalidRequestError" })

    const createdResponse = yield* request("/api/harness", {
      method: "POST",
      headers: { ...headers, "content-type": "application/json" },
      body: JSON.stringify({ provider: "codex", title: "Server-owned Codex", location: { directory: directory.path } }),
    })
    expect(createdResponse.status).toBe(200)
    const created = Schema.decodeUnknownSync(Detail)(yield* json(createdResponse))
    const sessionID = created.data.snapshot.sessionID
    const cursor = created.data.snapshot.cursor
    if (!cursor) return yield* Effect.die(new Error("Expected a harness snapshot cursor after creation"))
    expect(created.data).toMatchObject({
      snapshot: {
        sessionID,
        provider: "codex",
        lifecycle: "ready",
        freshness: "fresh",
        interactions: [],
        work: [],
        transcript: [],
      },
      capability: {
        provider: "codex",
        readiness: { state: "ready", protocol: "codex-app-server" },
        lifecycle: "ready",
        freshness: "fresh",
        actions: { submit: false, interrupt: false, respond: false, recover: false, retry: false, newRun: true },
      },
    })

    const listResponse = yield* request(`/api/session?directory=${encodeURIComponent(directory.path)}`, { headers })
    expect(listResponse.status).toBe(200)
    // SessionsResponse is the encoded protocol schema that produces the generated client's SessionListOutput.
    const listed = Schema.decodeUnknownSync(ListedSessions)(yield* json(listResponse))
    const discovered = listed.data.find((session) => session.id === sessionID)
    if (!discovered) return yield* Effect.die(new Error("Expected session.list to discover the harness session"))
    expect(discovered).toMatchObject({
      id: sessionID,
      executionKind: "harness",
      harness: { provider: "codex" },
    })
    expect(JSON.stringify(discovered)).not.toContain("server-only")
    expect(JSON.stringify(discovered)).not.toContain("operator-profile")

    const detailResponse = yield* request(`/api/harness/${sessionID}`, { headers })
    expect(detailResponse.status).toBe(200)
    expect(Schema.decodeUnknownSync(Detail)(yield* json(detailResponse))).toEqual(created)

    const snapshotResponse = yield* request(`/api/harness/${sessionID}/snapshot`, { headers })
    expect(snapshotResponse.status).toBe(200)
    expect(Schema.decodeUnknownSync(Snapshot)(yield* json(snapshotResponse))).toEqual({ data: created.data.snapshot })

    const logResponse = yield* request(`/api/harness/${sessionID}/log`, { headers })
    expect(logResponse.status).toBe(200)
    const log = Schema.decodeUnknownSync(Log)(yield* json(logResponse))
    expect(log.data).toHaveLength(1)
    expect(log.data[0]).toMatchObject({
      seq: cursor.watermark,
      event: { type: "harness.bound", data: { sessionID, provider: "codex" } },
    })

    const replayResponse = yield* request(`/api/harness/${sessionID}/log?after=${cursor.watermark}`, { headers })
    expect(replayResponse.status).toBe(200)
    expect(Schema.decodeUnknownSync(Log)(yield* json(replayResponse))).toEqual({ data: [] })
  }),
)

it.live("scopes harness readiness, public configuration, and creation to the selected directory", () =>
  Effect.gen(function* () {
    const root = yield* tmpdirScoped()
    const global = path.join(root.path, "global")
    const requested = path.join(root.path, "requested")
    const target = path.join(root.path, "target")
    yield* Effect.promise(() => Promise.all([fs.mkdir(global), fs.mkdir(requested), fs.mkdir(target)]))
    yield* Effect.promise(() =>
      Promise.all([
        fs.writeFile(
          path.join(global, "supercode.json"),
          JSON.stringify({ harness: { enabled: false, default: "claude" } }),
        ),
        fs.writeFile(
          path.join(target, "supercode.json"),
          JSON.stringify({ harness: { enabled: true, default: "codex" } }),
        ),
      ]),
    )
    const context = yield* Layer.build(
      createEmbeddedRoutes(
        {
          database: { path: ":memory:" },
          models: { fetch: false },
          config: { directory: global },
          fs: { filewatcher: false },
        },
        [readiness],
      ).pipe(Layer.provide(HttpServer.layerServices)),
    )
    const handler = Context.get(context, HttpRouter.HttpRouter)
      .asHttpEffect()
      .pipe(HttpEffect.toWebHandlerWith(context))
    const headers = { "x-supercode-directory": encodeURIComponent(requested) }
    const request = (route: string, init?: RequestInit) =>
      Effect.promise(() => handler(new Request(`http://supercode.local${route}`, init)))
    const json = (response: Response) => Effect.promise<unknown>(() => response.json())
    const location = `?location%5Bdirectory%5D=${encodeURIComponent(target)}`

    const defaultCapabilities = yield* request("/api/harness/capability", { headers })
    expect(defaultCapabilities.status).toBe(200)
    expect(
      Schema.decodeUnknownSync(Capabilities)(yield* json(defaultCapabilities)).data.find(
        (item) => item.provider === "codex",
      ),
    ).toMatchObject({ provider: "codex", readiness: { state: "unavailable" } })

    const targetCapabilities = yield* request(`/api/harness/capability${location}`, { headers })
    expect(targetCapabilities.status).toBe(200)
    expect(
      Schema.decodeUnknownSync(Capabilities)(yield* json(targetCapabilities)).data.find(
        (item) => item.provider === "codex",
      ),
    ).toMatchObject({ provider: "codex", readiness: { state: "ready", protocol: "codex-app-server" } })

    const targetConfig = yield* request(`/api/harness/config${location}`, { headers })
    expect(targetConfig.status).toBe(200)
    expect(Schema.decodeUnknownSync(Config)(yield* json(targetConfig))).toEqual({
      data: {
        enabled: true,
        default: "codex",
        providers: { codex: { enabled: true }, claude: { enabled: true } },
      },
    })

    const created = yield* request("/api/harness", {
      method: "POST",
      headers: { ...headers, "content-type": "application/json" },
      body: JSON.stringify({ provider: "codex", location: { directory: target } }),
    })
    expect(created.status).toBe(200)
    expect(Schema.decodeUnknownSync(Detail)(yield* json(created)).data.capability).toMatchObject({
      provider: "codex",
      readiness: { state: "ready", protocol: "codex-app-server" },
      actions: { newRun: true },
    })

    const rejected = yield* request("/api/harness", {
      method: "POST",
      headers: { "x-supercode-directory": encodeURIComponent(target), "content-type": "application/json" },
      body: JSON.stringify({ provider: "codex", location: { directory: requested } }),
    })
    expect(rejected.status).toBe(503)
  }),
)
