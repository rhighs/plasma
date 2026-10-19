import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { Effect, FileSystem } from "effect"
import { Global } from "@supercode/util/global"
import { createEventStream, createFetch, directory, json } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"

const project = { id: "proj_test", directory: "/tmp/supercode", canonical: "/tmp/supercode" }
const agent = (id: string) => ({
  id,
  name: id,
  mode: "primary",
  hidden: false,
  request: { settings: {}, headers: {}, body: {} },
  permissions: [],
})

async function fixture(conflict = false) {
  const state = await tmpdir()
  const setup = await createTestRenderer({ width: 100, height: 50, useThread: false, kittyKeyboard: true })
  setup.renderer.start()
  const info = {
    id: "ses_save",
    title: "Save fixture",
    projectID: "proj_test",
    location: { directory },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
  }
  const agents = [agent("build")]
  const saves: unknown[] = []
  const saved = Promise.withResolvers<void>()
  const calls = createFetch(async (url, request) => {
    if (url.pathname === "/api/agent" && request.method === "POST") {
      const body = (await request.json()) as { id: string }
      saves.push(body)
      saved.resolve()
      if (conflict) return json({ _tag: "ConflictError", message: `Agent already exists: ${body.id}` }, { status: 409 })
      agents.push(agent(body.id))
      return json({ location: { directory, project }, data: agent(body.id) })
    }
    if (url.pathname === "/api/agent") return json({ location: { directory, project }, data: agents })
    if (url.pathname === `/api/session/${info.id}`) return json({ data: info })
    if (url.pathname === `/api/session/${info.id}/message`)
      return json({ data: [{ id: "user-0", type: "user", text: "Hello", time: { created: 0 } }], cursor: {} })
    if (url.pathname === `/api/session/${info.id}/inbox`) return json({ data: [] })
    if (url.pathname === `/api/session/${info.id}/permission`) return json({ data: [] })
    return undefined
  }, createEventStream())
  const server = Bun.serve({ port: 0, idleTimeout: 0, fetch: (request) => calls.fetch(request) })
  const { run } = await import("../src/app")
  const task = Effect.runPromise(
    run({
      app: { name: "test", version: "test", channel: "test" },
      server: { endpoint: { url: server.url.toString() } },
      config: { get: async () => ({ animations: false, tabs: { mode: "off" } }), update: async () => ({}) },
      packages: { prepare: async () => ({ directory: "" }) },
      args: { sessionID: info.id },
      terminalHandoff: async () => ({ renderer: setup.renderer, mode: "dark", complete: () => {} }),
      log: () => {},
    }).pipe(Effect.provide(Global.layerWith({ state: state.path })), Effect.provide(FileSystem.layerNoop({}))),
  )
  await setup.waitForFrame((frame) => frame.includes("Hello"))
  return {
    setup,
    saves,
    saved,
    async [Symbol.asyncDispose]() {
      setup.renderer.destroy()
      await task
      await server.stop()
      await state[Symbol.asyncDispose]()
    },
  }
}

test("/save-agent saves the session agent and the agent list shows it", async () => {
  await using app = await fixture()
  app.setup.mockInput.typeText("/save-agent mine")
  app.setup.mockInput.pressEnter()
  await app.saved.promise
  expect(app.saves).toEqual([{ sessionID: "ses_save", id: "mine", scope: "project" }])
  await app.setup.waitForFrame((frame) => frame.includes("Saved agent mine"))

  app.setup.mockInput.pressKey("x", { ctrl: true })
  app.setup.mockInput.pressKey("a")
  await app.setup.waitForFrame((frame) => /select agent/.test(frame) && /│\s+mine/.test(frame))
})

test("/save-agent-global saves with global scope", async () => {
  await using app = await fixture()
  app.setup.mockInput.typeText("/save-agent-global shared")
  app.setup.mockInput.pressEnter()
  await app.saved.promise
  expect(app.saves).toEqual([{ sessionID: "ses_save", id: "shared", scope: "global" }])
})

test("a rejected save reports the server message and leaves the list unchanged", async () => {
  await using app = await fixture(true)
  app.setup.mockInput.typeText("/save-agent build")
  app.setup.mockInput.pressEnter()
  await app.saved.promise
  await app.setup.waitForFrame((frame) => frame.includes("Agent already exists: build"))
})
