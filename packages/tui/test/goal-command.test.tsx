import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { Effect, FileSystem } from "effect"
import { Global } from "@supercode/util/global"
import { createEventStream, createFetch, directory, json } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"

const session = (metadata: unknown) => ({
  id: "ses_goal",
  title: "Goal fixture",
  projectID: "project",
  location: { directory },
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 0, updated: 0 },
  metadata,
})

async function fixture(metadata: unknown = { theme: "dark" }) {
  const state = await tmpdir()
  const setup = await createTestRenderer({ width: 100, height: 30, useThread: false, kittyKeyboard: true })
  setup.renderer.start()
  const info = session(metadata)
  const requests: { method: string; path: string; body: unknown }[] = []
  const started = Promise.withResolvers<void>()
  const calls = createFetch(async (url, request) => {
    if (request.method !== "GET" && url.pathname.startsWith(`/api/session/${info.id}`)) {
      requests.push({ method: request.method, path: url.pathname, body: await request.clone().json() })
      if (url.pathname.endsWith("/synthetic")) {
        started.resolve()
        return json({ data: {} })
      }
      return new Response(null, { status: 204 })
    }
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
      config: {
        get: async () => ({ animations: false, tabs: { mode: "off" } }),
        update: async () => ({}),
      },
      packages: { prepare: async () => ({ directory: "" }) },
      args: { sessionID: info.id },
      terminalHandoff: async () => ({ renderer: setup.renderer, mode: "dark", complete: () => {} }),
      log: () => {},
    }).pipe(Effect.provide(Global.layerWith({ state: state.path })), Effect.provide(FileSystem.layerNoop({}))),
  )
  await setup.waitForFrame((frame) => frame.includes("Hello"))
  return {
    setup,
    requests,
    started,
    async [Symbol.asyncDispose]() {
      setup.renderer.destroy()
      await task
      await server.stop()
      await state[Symbol.asyncDispose]()
    },
  }
}

const set = (text: string) => [
  {
    method: "PATCH",
    path: "/api/session/ses_goal",
    body: { metadata: { theme: "dark", goal: { text, status: "active" } } },
  },
  {
    method: "POST",
    path: "/api/session/ses_goal/synthetic",
    body: expect.objectContaining({ description: `Goal set: ${text}`, metadata: { goal: "start" } }),
  },
]

test("/goal <condition> stores the goal in session metadata and asks the agent to start", async () => {
  await using app = await fixture()
  app.setup.mockInput.typeText("/goal Ship the parser")
  app.setup.mockInput.pressEnter()
  await app.started.promise
  expect(app.requests).toEqual(set("Ship the parser"))
})

test("/goal without a goal asks for the condition and sets it on submit", async () => {
  await using app = await fixture()
  // The trailing space keeps the command popup from staying open, the way the completion inserts one.
  app.setup.mockInput.typeText("/goal ")
  app.setup.mockInput.pressEnter()
  await app.setup.waitForFrame((frame) => frame.includes("session goal") && frame.includes("work toward"))
  app.setup.mockInput.typeText("Ship the parser")
  app.setup.mockInput.pressEnter()
  await app.started.promise
  expect(app.requests).toEqual(set("Ship the parser"))
})

test("/goal with a goal reopens the condition prefilled and replaces it on submit", async () => {
  await using app = await fixture({ theme: "dark", goal: { text: "Ship the parser", status: "active" } })
  app.setup.mockInput.typeText("/goal ")
  app.setup.mockInput.pressEnter()
  await app.setup.waitForFrame(
    (frame) => frame.includes("change the session goal") && frame.includes("Ship the parser"),
  )
  expect(app.requests).toEqual([])
  app.setup.mockInput.pressEnter()
  await app.started.promise
  expect(app.requests).toEqual(set("Ship the parser"))
})

test("ctrl+x shift+g deletes the goal from session metadata", async () => {
  await using app = await fixture({ theme: "dark", goal: { text: "Ship the parser", status: "completed" } })
  app.setup.mockInput.pressKey("x", { ctrl: true })
  app.setup.mockInput.pressKey("G", { shift: true })
  await app.setup.waitFor(() => app.requests.length === 1)
  expect(app.requests).toEqual([
    {
      method: "PATCH",
      path: "/api/session/ses_goal",
      body: { metadata: { theme: "dark" } },
    },
  ])
})

test("/goal status reports the goal without writing anything", async () => {
  await using app = await fixture({ theme: "dark", goal: { text: "Ship the parser", status: "paused" } })
  app.setup.mockInput.typeText("/goal status")
  app.setup.mockInput.pressEnter()
  await app.setup.waitForFrame((frame) => frame.includes("Goal paused: Ship the parser"))
  expect(app.requests).toEqual([])
})

test("/goal clear removes the goal from session metadata", async () => {
  await using app = await fixture({ theme: "dark", goal: { text: "Ship the parser", status: "active" } })
  app.setup.mockInput.typeText("/goal clear")
  app.setup.mockInput.pressEnter()
  await app.setup.waitFor(() => app.requests.length === 1)
  expect(app.requests).toEqual([
    { method: "PATCH", path: "/api/session/ses_goal", body: { metadata: { theme: "dark" } } },
  ])
})

test("/goal clear without a goal says so and writes nothing", async () => {
  await using app = await fixture()
  app.setup.mockInput.typeText("/goal clear")
  app.setup.mockInput.pressEnter()
  await app.setup.waitForFrame((frame) => frame.includes("No goal set"))
  expect(app.requests).toEqual([])
})
