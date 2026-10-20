import fs from "node:fs/promises"
import path from "node:path"
import { expect } from "bun:test"
import { Config } from "@supercode/schema/config"
import { Effect, Schema } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { startServer } from "./fixture/server"
import { AbsolutePath } from "@supercode/schema/schema"

it.live("returns ordered config entries for the requested directory", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-config-endpoint-")))
    const global = path.join(tmp.path, "global")
    const project = path.join(tmp.path, "project")
    const config = path.join(project, "supercode.json")
    yield* Effect.promise(() =>
      Promise.all([fs.mkdir(global, { recursive: true }), fs.mkdir(project, { recursive: true })]),
    )
    yield* Effect.promise(() =>
      fs.writeFile(
        config,
        JSON.stringify({
          permissions: [
            { action: "shell", resource: "*", effect: "ask" },
            { action: "shell", resource: "git status", effect: "allow" },
          ],
          mcp: { servers: { docs: { type: "remote", url: "https://example.com/mcp" } } },
          harness: {
            enabled: true,
            default: "codex",
            providers: { codex: { executable: "/server-only/codex", profile: "work" } },
          },
        }),
      ),
    )
    const server = yield* startServer(global)
    const url = new URL("/api/config", server.base)
    url.searchParams.set("location[directory]", project)
    const response = yield* Effect.promise(() => fetch(url, { headers: server.headers }))
    const body: unknown = yield* Effect.promise(() => response.json())
    const entries = Schema.decodeUnknownSync(Schema.Array(Config.Entry))(body)

    expect(response.status).toBe(200)
    expect(Array.isArray(entries)).toBe(true)
    const document = entries.find(
      (entry): entry is Config.Document => entry.type === "document" && entry.path === config,
    )
    expect(document?.info.permissions).toEqual([
      { action: "shell", resource: "*", effect: "ask" },
      { action: "shell", resource: "git status", effect: "allow" },
    ])
    expect(document?.path).toBe(AbsolutePath.make(config))
    if (!Array.isArray(body)) throw new Error("Expected a config entry array")
    const raw = body.find((entry) => isRecord(entry) && entry["type"] === "document" && entry["path"] === config)
    if (!isRecord(raw) || !isRecord(raw["info"])) throw new Error("Expected a config document")
    expect(raw["info"]).not.toHaveProperty("default_agent")
    expect(raw["info"]).not.toHaveProperty("model")
    const mcp = raw["info"]["mcp"]
    if (!isRecord(mcp) || !isRecord(mcp["servers"]) || !isRecord(mcp["servers"]["docs"]))
      throw new Error("Expected an MCP server config")
    expect(mcp["servers"]["docs"]).not.toHaveProperty("headers")
    expect(mcp["servers"]["docs"]).not.toHaveProperty("oauth")
    const harness = raw["info"]["harness"]
    if (!isRecord(harness)) throw new Error("Expected a harness config")
    expect(harness).toMatchObject({ enabled: true, default: "codex", providers: { codex: {} } })
    expect(JSON.stringify(harness)).not.toContain("/server-only/codex")
    expect(JSON.stringify(harness)).not.toContain("work")
  }),
)

it.live("updates the global shell without replacing unrelated JSONC", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-config-shells-")))
    const global = path.join(tmp.path, "global")
    const config = path.join(global, "supercode.jsonc")
    yield* Effect.promise(() => fs.mkdir(global, { recursive: true }))
    yield* Effect.promise(() =>
      fs.writeFile(
        config,
        `{
  // keep this comment
  "model": "provider/model",
  "shell": "bash"
}
`,
      ),
    )
    const server = yield* startServer(global)
    const response = yield* Effect.promise(() =>
      fetch(new URL("/api/experimental/config", server.base), {
        method: "PATCH",
        headers: { ...server.headers, "content-type": "application/json" },
        body: JSON.stringify({ shell: "/bin/zsh" }),
      }),
    )

    expect(response.status).toBe(204)
    const text = yield* Effect.promise(() => fs.readFile(config, "utf8"))
    expect(text).toContain("// keep this comment")
    expect(text).toContain('"model": "provider/model"')
    expect(text).toContain('"shell": "/bin/zsh"')

    const shells = yield* Effect.promise(() =>
      fetch(new URL("/api/config/shell", server.base), { headers: server.headers }),
    )
    expect(shells.status).toBe(200)
    expect(Array.isArray(yield* Effect.promise(() => shells.json()))).toBe(true)
  }),
)

it.live(
  "returns only catalog-verified settings, never resolved credentials, private instructions or raw references",
  () =>
    Effect.gen(function* () {
      const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-safe-settings-")))
      const global = path.join(tmp.path, "global")
      const project = path.join(tmp.path, "project")
      yield* Effect.promise(() => Promise.all([fs.mkdir(global), fs.mkdir(project)]))
      yield* Effect.promise(() => fs.writeFile(path.join(global, "credential.txt"), "private-test-credential"))
      yield* Effect.promise(() =>
        fs.writeFile(
          path.join(global, "supercode.json"),
          JSON.stringify({
            model: "custom/chat",
            model_tiers: { strong: "custom/chat" },
            providers: {
              custom: {
                package: "aisdk:@ai-sdk/openai-compatible",
                settings: {
                  apiKey: "{file:credential.txt}",
                },
                models: { chat: {} },
              },
            },
            agents: { helper: { model: "custom/chat", system: "private standing instruction" } },
            instructions: ["{file:credential.txt}"],
          }),
        ),
      )
      yield* Effect.promise(() =>
        fs.writeFile(
          path.join(project, "supercode.json"),
          JSON.stringify({
            username: "{file:../global/credential.txt}",
          }),
        ),
      )
      const server = yield* startServer(global)
      const url = new URL("/api/config/settings", server.base)
      url.searchParams.set("location[directory]", project)
      const response = yield* Effect.promise(() => fetch(url, { headers: server.headers }))
      expect(response.status).toBe(200)
      const body: unknown = yield* Effect.promise(() => response.json())
      expect(body).toMatchObject({
        model: { providerID: "custom", id: "chat" },
        modelSource: "configured",
        tiers: [
          { tier: "fast" },
          { tier: "standard" },
          { tier: "strong", model: { providerID: "custom", id: "chat" } },
        ],
        agents: [{ id: "helper", model: { providerID: "custom", id: "chat" } }],
      })
      const json = JSON.stringify(body)
      for (const secret of [
        "private-test-credential",
        "private standing instruction",
        "{file:",
        "apiKey",
        "instructions",
        "username",
      ])
        expect(json).not.toContain(secret)
    }),
)

it.live("only safe catalog-backed global patches persist; project overrides and secret references remain intact", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-safe-settings-patch-")))
    const global = path.join(tmp.path, "global")
    const project = path.join(tmp.path, "project")
    yield* Effect.promise(() => Promise.all([fs.mkdir(global), fs.mkdir(project)]))
    const globalFile = path.join(global, "supercode.json")
    const projectFile = path.join(project, "supercode.json")
    yield* Effect.promise(() => fs.writeFile(path.join(global, "token.txt"), "private-token"))
    yield* Effect.promise(() =>
      fs.writeFile(
        globalFile,
        JSON.stringify({
          model: "custom/chat",
          providers: {
            custom: {
              package: "aisdk:@ai-sdk/openai-compatible",
              settings: { apiKey: "{file:token.txt}" },
              models: { chat: {}, fast: {} },
            },
          },
        }),
      ),
    )
    yield* Effect.promise(() => fs.writeFile(projectFile, JSON.stringify({ model: "custom/chat", shell: "/bin/sh" })))
    const server = yield* startServer(global)
    const url = new URL("/api/config/settings", server.base)
    const patch = (body: unknown) =>
      fetch(url, {
        method: "PATCH",
        headers: { ...server.headers, "content-type": "application/json" },
        body: JSON.stringify(body),
      })
    const invalid = yield* Effect.promise(() => patch({ model: { providerID: "custom", id: "not-installed" } }))
    expect(invalid.status).toBe(400)
    const variant = yield* Effect.promise(() =>
      patch({ model: { providerID: "custom", id: "chat", variant: "missing" } }),
    )
    expect(variant.status).toBe(400)
    const beforeUnsafe = yield* Effect.promise(() => fs.readFile(globalFile, "utf8"))
    const unsafe = yield* Effect.promise(() => patch({ providers: { custom: { settings: { apiKey: "plaintext" } } } }))
    // HttpApi ignores unknown payload fields; the narrow handler still cannot persist one.
    expect(unsafe.status).toBe(204)
    expect(yield* Effect.promise(() => fs.readFile(globalFile, "utf8"))).toBe(beforeUnsafe)
    const valid = yield* Effect.promise(() =>
      patch({
        model: { providerID: "custom", id: "fast" },
        model_tiers: { fast: { providerID: "custom", id: "fast" }, strong: { providerID: "custom", id: "chat" } },
      }),
    )
    expect(valid.status).toBe(204)
    const globalText = yield* Effect.promise(() => fs.readFile(globalFile, "utf8"))
    expect(globalText).toContain('"model": "custom/fast"')
    expect(globalText).toContain("{file:token.txt}")
    expect(yield* Effect.promise(() => fs.readFile(projectFile, "utf8"))).toBe(
      JSON.stringify({
        model: "custom/chat",
        shell: "/bin/sh",
      }),
    )
    url.searchParams.set("location[directory]", project)
    const view = yield* Effect.promise(() => fetch(url, { headers: server.headers }))
    expect(yield* Effect.promise(() => view.json())).toMatchObject({
      model: { providerID: "custom", id: "chat" },
      globalModel: { providerID: "custom", id: "fast" },
      globalDiffers: true,
      tiers: [
        { tier: "fast", model: { providerID: "custom", id: "fast" } },
        { tier: "standard" },
        { tier: "strong", globalModel: { providerID: "custom", id: "chat" } },
      ],
    })
  }),
)

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}
