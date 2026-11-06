import fs from "node:fs/promises"
import path from "node:path"
import { expect } from "bun:test"
import { Aclp } from "@plasma/schema/aclp"
import { Effect, Schema } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { startServer } from "./fixture/server"

const provider = path.join(import.meta.dir, "../../aclp/examples/provider.ts")

it.live("lists configured context providers without env values", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("plasma-aclp-endpoint-")))
    const global = path.join(tmp.path, "global")
    const project = path.join(tmp.path, "project")
    yield* Effect.promise(() =>
      Promise.all([fs.mkdir(global, { recursive: true }), fs.mkdir(project, { recursive: true })]),
    )
    yield* Effect.promise(() =>
      fs.writeFile(
        path.join(project, "plasma.json"),
        JSON.stringify({
          aclp: {
            providers: {
              notes: {
                command: ["bun", provider],
                env: { TOKEN: "secret-value" },
                max_tokens: 500,
                events: ["tool.completed"],
                input_fields: ["tool_name"],
              },
              off: { command: ["bun", provider], enabled: false, required: true },
            },
          },
        }),
      ),
    )
    const server = yield* startServer(global)
    const url = new URL("/api/aclp", server.base)
    url.searchParams.set("location[directory]", project)
    const response = yield* Effect.promise(() => fetch(url, { headers: server.headers }))
    const text = yield* Effect.promise(() => response.text())
    const body: { data: unknown } = JSON.parse(text)
    const rows = Schema.decodeUnknownSync(Schema.Array(Aclp.Provider))(body.data)

    expect(response.status).toBe(200)
    expect(text).not.toContain("secret-value")
    expect(rows.map((row) => row.id).toSorted()).toEqual(["notes", "off"])
    expect(rows.find((row) => row.id === "notes")).toMatchObject({
      enabled: true,
      required: false,
      env_keys: ["TOKEN"],
      max_tokens: 500,
      events: ["tool.completed"],
      input_fields: ["tool_name"],
      state: "idle",
    })
    expect(rows.find((row) => row.id === "off")).toMatchObject({ events: [], input_fields: [] })
    expect(rows.find((row) => row.id === "notes")?.profiles).toBeUndefined()
    expect(rows.find((row) => row.id === "off")).toMatchObject({ enabled: false, required: true })
  }),
)

it.live("patches providers without dropping env and rejects a new provider without a command", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("plasma-aclp-patch-")))
    const global = path.join(tmp.path, "global")
    yield* Effect.promise(() => fs.mkdir(global, { recursive: true }))
    const file = path.join(global, "plasma.json")
    yield* Effect.promise(() =>
      fs.writeFile(
        file,
        JSON.stringify({ aclp: { providers: { notes: { command: ["bun", provider], env: { TOKEN: "kept" } } } } }),
      ),
    )
    const server = yield* startServer(global)
    const patch = (aclp: unknown) =>
      fetch(new URL("/api/config/settings", server.base), {
        method: "PATCH",
        headers: { ...server.headers, "content-type": "application/json" },
        body: JSON.stringify({ aclp }),
      })
    const read = () => fs.readFile(file, "utf8").then((text) => JSON.parse(text).aclp.providers)

    const toggled = yield* Effect.promise(() => patch({ providers: { notes: { enabled: false, max_tokens: 300 } } }))
    expect(toggled.status).toBe(204)
    expect((yield* Effect.promise(read)).notes).toMatchObject({
      enabled: false,
      max_tokens: 300,
      env: { TOKEN: "kept" },
    })

    const added = yield* Effect.promise(() => patch({ providers: { docs: { command: ["bun", provider] } } }))
    expect(added.status).toBe(204)
    expect(Object.keys(yield* Effect.promise(read)).toSorted()).toEqual(["docs", "notes"])

    const bare = yield* Effect.promise(() => patch({ providers: { ghost: { enabled: true } } }))
    expect(bare.status).toBe(400)
    const badId = yield* Effect.promise(() => patch({ providers: { "bad id": { command: ["x"] } } }))
    expect(badId.status).toBe(400)

    const removed = yield* Effect.promise(() => patch({ providers: { notes: null } }))
    expect(removed.status).toBe(204)
    expect(Object.keys(yield* Effect.promise(read))).toEqual(["docs"])
  }),
)
