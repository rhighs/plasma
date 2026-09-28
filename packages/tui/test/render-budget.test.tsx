import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { Effect, FileSystem } from "effect"
import { Global } from "@supercode/util/global"
import type { SessionMessageInfo } from "@supercode/client"
import { createEventStream, createFetch, directory, json } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"

const session = {
  id: "ses_render_budget",
  title: "Render budget",
  projectID: "proj_test",
  location: { directory },
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 0, updated: 0 },
}
const model = { providerID: "fixture", id: "fixture" }
const messages: SessionMessageInfo[] = Array.from({ length: 10 }, (_, index) => [
  { type: "user" as const, id: `user-${index}`, text: `Turn ${index}`, time: { created: index * 10 } },
  {
    type: "assistant" as const,
    id: `answer-${index}`,
    agent: "build",
    model,
    finish: "stop" as const,
    time: { created: index * 10 + 1, completed: index * 10 + 2 },
    content: [{ type: "text" as const, text: `Answer ${index}\n\n\`\`\`ts\nconst x = ${index}\n\`\`\`` }],
  },
]).flat()

// Counts render passes of the real app over a quiet window, after startup settled.
async function renderPasses(input: { running: boolean; config?: Record<string, unknown>; window?: number }) {
  await using state = await tmpdir()
  const setup = await createTestRenderer({ width: 100, height: 30, useThread: false, targetFps: 60 })
  const calls = createFetch((url) => {
    if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
    if (url.pathname === "/api/session/active") return json({ data: input.running ? { [session.id]: {} } : {} })
    if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
    if (url.pathname === `/api/session/${session.id}/message`) return json({ data: messages.toReversed(), cursor: {} })
    if (url.pathname === `/api/session/${session.id}/inbox` || url.pathname === `/api/session/${session.id}/permission`)
      return json({ data: [] })
  }, createEventStream())
  const server = Bun.serve({ port: 0, idleTimeout: 0, fetch: (request) => calls.fetch(request) })
  const { run } = await import("../src/app")
  const task = Effect.runPromise(
    run({
      app: { name: "test", version: "test", channel: "test" },
      server: { endpoint: { url: server.url.toString() } },
      config: { get: async () => input.config ?? {}, update: async () => ({}) },
      packages: { prepare: async () => ({ directory: "" }) },
      args: { sessionID: session.id },
      terminalHandoff: async () => ({ renderer: setup.renderer, mode: "dark", complete: () => {} }),
      log: () => {},
    }).pipe(Effect.provide(Global.layerWith({ state: state.path })), Effect.provide(FileSystem.layerNoop({}))),
  )
  try {
    // Poll instead of waitForFrame: an idle renderer schedules no frames to wait on.
    for (let i = 0; i < 100 && !setup.captureCharFrame().includes("Answer 9"); i++) await Bun.sleep(100)
    expect(setup.captureCharFrame()).toContain("Answer 9")
    await Bun.sleep(1000)
    const before = setup.renderer.getStats().frameCount
    await Bun.sleep(input.window ?? 2000)
    return setup.renderer.getStats().frameCount - before
  } finally {
    setup.renderer.destroy()
    await task
    await server.stop()
  }
}

test("an idle open session does not render", async () => {
  expect(await renderPasses({ running: false })).toBe(0)
}, 20000)

test("the running prompt spinner repaints a few times a second, not every 40ms", async () => {
  // Tabs off, so the prompt spinner is the only animation left on screen.
  const passes = await renderPasses({ running: true, config: { tabs: { enabled: false } } })
  expect(passes).toBeGreaterThan(0)
  expect(passes).toBeLessThanOrEqual(22)
}, 20000)

test("continuous running animations are capped below the input frame rate", async () => {
  const passes = await renderPasses({ running: true })
  expect(passes).toBeGreaterThan(0)
  expect(passes).toBeLessThanOrEqual(66)
}, 20000)

test("disabled animations leave a running session static", async () => {
  expect(await renderPasses({ running: true, config: { animations: false } })).toBe(0)
}, 20000)
