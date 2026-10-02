import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { Effect, FileSystem } from "effect"
import { Global } from "@supercode/util/global"
import { createEventStream, createFetch, directory, json } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"

test("a step waiting on retry backoff shows why, when, and how to retry now", async () => {
  await using state = await tmpdir()
  const setup = await createTestRenderer({ width: 120, height: 30, useThread: false, kittyKeyboard: true })
  setup.renderer.start()
  const session = {
    id: "ses_retry",
    title: "Retry fixture",
    projectID: "project",
    location: { directory },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
  }
  const messages = [
    { id: "user-0", type: "user", text: "Hit the rate limit", time: { created: 0 } },
    {
      id: "assistant-0",
      type: "assistant",
      agent: "build",
      model: { providerID: "test", id: "test" },
      content: [],
      retry: { attempt: 2, at: Date.now() + 600_000, error: { type: "provider.rate-limit", message: "Rate limited" } },
      time: { created: 1 },
    },
  ]
  const retried = Promise.withResolvers<void>()
  const calls = createFetch((url, request) => {
    if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
    if (url.pathname === "/api/session/active") return json({ data: { [session.id]: { type: "running" } } })
    if (url.pathname === `/api/session/${session.id}/message`) return json({ data: messages.toReversed(), cursor: {} })
    if (url.pathname === `/api/session/${session.id}/inbox`) return json({ data: [] })
    if (url.pathname === `/api/session/${session.id}/permission`) return json({ data: [] })
    if (request.method === "POST" && url.pathname === `/api/session/${session.id}/retry`) {
      retried.resolve()
      return json({ retried: true })
    }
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
    const frame = await setup.waitForFrame((frame) => frame.includes("retry now"))
    expect(frame).toMatch(/Retrying in (9m|10m) \d+s \(at .+\) · attempt 2 · Rate limited/)
    await setup.waitForFrame((frame) => /Retrying in \d+s · attempt 2/.test(frame))
    expect(frame).toContain("ctrl+x shift+r retry now")
    setup.mockInput.pressKey("x", { ctrl: true })
    setup.mockInput.pressKey("R", { shift: true })
    await retried.promise
  } finally {
    setup.renderer.destroy()
    await task
    await server.stop()
  }
})
