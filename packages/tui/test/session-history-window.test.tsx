import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { Effect, FileSystem } from "effect"
import { Global } from "@supercode/util/global"
import type { SessionMessageInfo } from "@supercode/client"
import { createEventStream, createFetch, directory, json } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"

test("history read back to the first message survives new messages while the reader stays there", async () => {
  await using state = await tmpdir()
  const setup = await createTestRenderer({ width: 100, height: 30, useThread: false, kittyKeyboard: true })
  setup.renderer.start()
  const session = {
    id: "ses_history_window",
    title: "History window",
    projectID: "proj_test",
    location: { directory },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
  }
  // More than twice the store's 200-message window.
  const messages: SessionMessageInfo[] = Array.from({ length: 450 }, (_, index) => ({
    type: "user" as const,
    id: `msg_${String(index).padStart(4, "0")}`,
    text: `Turn ${index}`,
    time: { created: index },
  }))
  const events = createEventStream()
  const calls = createFetch((url) => {
    if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
    if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
    if (url.pathname === `/api/session/${session.id}/message`) {
      // Pages run newest first; a cursor is the index where the previous page stopped.
      const cursor = url.searchParams.get("cursor")
      const end = cursor === null ? messages.length : Number(cursor)
      const start = Math.max(0, end - Number(url.searchParams.get("limit") ?? 50))
      return json({ data: messages.slice(start, end).toReversed(), cursor: start > 0 ? { next: String(start) } : {} })
    }
    if (url.pathname === `/api/session/${session.id}/inbox` || url.pathname === `/api/session/${session.id}/permission`)
      return json({ data: [] })
  }, events)
  const server = Bun.serve({ port: 0, idleTimeout: 0, fetch: (request) => calls.fetch(request) })
  const { run } = await import("../src/app")
  const task = Effect.runPromise(
    run({
      app: { name: "test", version: "test", channel: "test" },
      server: { endpoint: { url: server.url.toString() } },
      config: {
        get: async () => ({
          animations: false,
          tabs: { enabled: false },
          keybinds: { "session.first": "ctrl+shift+f" },
        }),
        update: async () => ({}),
      },
      packages: { prepare: async () => ({ directory: "" }) },
      args: { sessionID: session.id },
      terminalHandoff: async () => ({ renderer: setup.renderer, mode: "dark", complete: () => {} }),
      log: () => {},
    }).pipe(Effect.provide(Global.layerWith({ state: state.path })), Effect.provide(FileSystem.layerNoop({}))),
  )
  try {
    await setup.waitForFrame((frame) => frame.includes("Turn 449"))
    setup.mockInput.pressKey("f", { ctrl: true, shift: true })
    await setup.waitForFrame((frame) => /Turn 0\b/.test(frame))
    await setup.waitForVisualIdle({ quietFrames: 3 })

    // Each live message past the window would trim the oldest ones unless the reader holds them.
    for (const index of [0, 1]) {
      events.emit({
        id: `evt_agent_${index}`,
        created: 1_000 + index,
        type: "session.agent.selected",
        durable: { aggregateID: session.id, seq: 1_000 + index, version: 1 },
        data: { sessionID: session.id, agent: index === 0 ? "plan" : "build" },
      })
    }
    await Bun.sleep(100)
    await setup.waitForVisualIdle({ quietFrames: 3 })
    expect(setup.captureCharFrame()).toMatch(/Turn 0\b/)
  } finally {
    setup.renderer.destroy()
    await task
    await server.stop()
  }
}, 30_000)
