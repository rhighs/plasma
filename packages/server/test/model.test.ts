import fs from "node:fs/promises"
import path from "node:path"
import { expect } from "bun:test"
import { Effect, Schedule } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { startServer } from "./fixture/server"

it.live("lists models without blocking on plugin initialization", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-model-endpoint-")))
    yield* Effect.promise(() =>
      fs.writeFile(
        path.join(tmp.path, "supercode.json"),
        JSON.stringify({
          providers: {
            custom: {
              package: "aisdk:@ai-sdk/openai-compatible",
              settings: { apiKey: "secret" },
              models: { chat: {} },
            },
          },
        }),
      ),
    )
    const server = yield* startServer(tmp.path)
    const url = new URL("/api/model", server.base)
    url.searchParams.set("location[directory]", tmp.path)
    const request = Effect.fnUntraced(function* () {
      const response = yield* Effect.promise(() => fetch(url, { headers: server.headers }))
      expect(response.status).toBe(200)
      const body: unknown = yield* Effect.promise(() => response.json())
      if (!isRecord(body) || !Array.isArray(body["data"])) throw new Error("Expected a model list response")
      return body["data"].some((model) => isRecord(model) && model["providerID"] === "custom" && model["id"] === "chat")
    })
    yield* request().pipe(
      Effect.filterOrFail((found) => found),
      Effect.retry(Schedule.spaced("10 millis")),
      Effect.timeout("2 seconds"),
    )
  }),
)

it.live("safe catalog includes default and variants without provider or model credentials", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-safe-catalog-")))
    yield* Effect.promise(() => fs.writeFile(path.join(tmp.path, "token.txt"), "private-catalog-token"))
    yield* Effect.promise(() =>
      fs.writeFile(
        path.join(tmp.path, "supercode.json"),
        JSON.stringify({
          model: "custom/chat#deep",
          providers: {
            custom: {
              package: "aisdk:@ai-sdk/openai-compatible",
              settings: { apiKey: "{file:token.txt}" },
              headers: { Authorization: "secret-header" },
              models: { chat: { variants: [{ id: "deep", headers: { "X-Secret": "secret-variant" } }] } },
            },
          },
        }),
      ),
    )
    const server = yield* startServer(tmp.path)
    const url = new URL("/api/model/catalog", server.base)
    url.searchParams.set("location[directory]", tmp.path)
    const response = yield* Effect.promise(() => fetch(url, { headers: server.headers }))
    expect(response.status).toBe(200)
    const body: unknown = yield* Effect.promise(() => response.json())
    expect(body).toMatchObject({
      data: {
        defaultModel: { providerID: "custom", id: "chat", variant: "deep" },
        models: [{ providerID: "custom", id: "chat", variants: ["deep"] }],
      },
    })
    const text = JSON.stringify(body)
    for (const secret of [
      "private-catalog-token",
      "secret-header",
      "secret-variant",
      "apiKey",
      "headers",
      "settings",
      "{file:",
    ])
      expect(text).not.toContain(secret)
  }),
)

it.live("switches a durable existing session model and variant without admitting a prompt", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-model-switch-")))
    yield* Effect.promise(() =>
      fs.writeFile(
        path.join(tmp.path, "supercode.json"),
        JSON.stringify({
          providers: {
            custom: {
              package: "aisdk:@ai-sdk/openai-compatible",
              settings: { apiKey: "fixture-no-network" },
              models: {
                chat: {},
                fast: { variants: [{ id: "deep" }] },
              },
            },
          },
        }),
      ),
    )
    const server = yield* startServer(tmp.path)
    const create = yield* Effect.promise(() =>
      fetch(new URL("/api/session", server.base), {
        method: "POST",
        headers: { ...server.headers, "content-type": "application/json" },
        body: JSON.stringify({ location: { directory: tmp.path }, model: { providerID: "custom", id: "chat" } }),
      }),
    )
    expect(create.status).toBe(200)
    const created: unknown = yield* Effect.promise(() => create.json())
    if (!isRecord(created) || !isRecord(created["data"]) || typeof created["data"]["id"] !== "string")
      throw new Error("Expected created session")
    const sessionID = created["data"]["id"]
    const switched = yield* Effect.promise(() =>
      fetch(new URL(`/api/session/${sessionID}/model`, server.base), {
        method: "POST",
        headers: { ...server.headers, "content-type": "application/json" },
        body: JSON.stringify({ model: { providerID: "custom", id: "fast", variant: "deep" } }),
      }),
    )
    expect(switched.status).toBe(204)
    const session = yield* Effect.promise(() =>
      fetch(new URL(`/api/session/${sessionID}`, server.base), { headers: server.headers }),
    )
    const body: unknown = yield* Effect.promise(() => session.json())
    expect(body).toMatchObject({
      data: { id: sessionID, model: { providerID: "custom", id: "fast", variant: "deep" } },
    })
  }),
)

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}
