import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { Effect, FileSystem } from "effect"
import { Global } from "@supercode/util/global"
import { createEventStream, createFetch, directory, json } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"

test("/goal set stores the goal in session metadata and asks the agent to start", async () => {
  await using state = await tmpdir()
  const setup = await createTestRenderer({ width: 100, height: 30, useThread: false, kittyKeyboard: true })
  setup.renderer.start()
  const session = {
    id: "ses_goal",
    title: "Goal fixture",
    projectID: "project",
    location: { directory },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
    metadata: { theme: "dark" },
  }
  const requests: { method: string; path: string; body: unknown }[] = []
  const started = Promise.withResolvers<void>()
  const calls = createFetch(async (url, request) => {
    if (request.method !== "GET" && url.pathname.startsWith(`/api/session/${session.id}`)) {
      requests.push({ method: request.method, path: url.pathname, body: await request.clone().json() })
      if (url.pathname.endsWith("/synthetic")) {
        started.resolve()
        return json({ data: {} })
      }
      return new Response(null, { status: 204 })
    }
    if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
    if (url.pathname === `/api/session/${session.id}/message`)
      return json({ data: [{ id: "user-0", type: "user", text: "Hello", time: { created: 0 } }], cursor: {} })
    if (url.pathname === `/api/session/${session.id}/inbox`) return json({ data: [] })
    if (url.pathname === `/api/session/${session.id}/permission`) return json({ data: [] })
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
      args: { sessionID: session.id },
      terminalHandoff: async () => ({ renderer: setup.renderer, mode: "dark", complete: () => {} }),
      log: () => {},
    }).pipe(Effect.provide(Global.layerWith({ state: state.path })), Effect.provide(FileSystem.layerNoop({}))),
  )
  try {
    await setup.waitForFrame((frame) => frame.includes("Hello"))
    await setup.mockInput.typeText("/goal set Ship the parser")
    setup.mockInput.pressEnter()
    await started.promise
    expect(requests).toEqual([
      {
        method: "PATCH",
        path: `/api/session/${session.id}`,
        body: { metadata: { theme: "dark", goal: { text: "Ship the parser", status: "active" } } },
      },
      {
        method: "POST",
        path: `/api/session/${session.id}/synthetic`,
        body: expect.objectContaining({ description: "Goal set: Ship the parser", metadata: { goal: "start" } }),
      },
    ])
  } finally {
    setup.renderer.destroy()
    await task
    await server.stop()
  }
})
