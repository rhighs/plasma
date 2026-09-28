import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { Effect, FileSystem } from "effect"
import { Global } from "@supercode/util/global"
import { createEventStream, createFetch, directory, json } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"

test("/context lists the next request by category with right-aligned, marked estimates", async () => {
  await using state = await tmpdir()
  const setup = await createTestRenderer({ width: 100, height: 36, useThread: false, kittyKeyboard: true })
  setup.renderer.start()
  const session = {
    id: "ses_context",
    title: "Context fixture",
    projectID: "project",
    location: { directory },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
  }
  const calls = createFetch((url) => {
    if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
    if (url.pathname === `/api/session/${session.id}/message`)
      return json({ data: [{ id: "user-0", type: "user", text: "Hello", time: { created: 0 } }], cursor: {} })
    if (url.pathname === `/api/session/${session.id}/inbox`) return json({ data: [] })
    if (url.pathname === `/api/session/${session.id}/permission`) return json({ data: [] })
    if (url.pathname === `/api/session/${session.id}/context/breakdown`)
      return json({
        data: {
          model: { providerID: "demo", id: "model" },
          limit: { context: 200_000, input: 150_000 },
          measured: 4_050,
          total: 5_370,
          estimated: true,
          categories: [
            { category: "system", tokens: 542 },
            { category: "instructions", tokens: 1_027 },
            { category: "tool_results", tokens: 3_156 },
            { category: "mcp", tokens: 645 },
          ],
          compaction: { messageID: "msg_compaction", reason: "auto", time: 0 },
        },
      })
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
    await setup.mockInput.typeText("/context")
    setup.mockInput.pressEnter()
    const frame = await setup.waitForFrame((frame) => frame.includes("MCP & Code Mode tools"))
    expect(frame).toContain("By category")
    const lines = frame.split("\n")
    const line = (title: string) => {
      const found = lines.find((item) => item.includes(title))
      if (!found) throw new Error(`Missing row: ${title}\n${frame}`)
      return found.trimEnd()
    }
    expect(line("System prompt")).toMatch(/~542 +0\.4%$/)
    expect(line("Tool calls & results")).toMatch(/~3\.2K +2\.1%$/)
    expect(line("MCP & Code Mode tools")).toMatch(/~645 +0\.4%$/)
    expect(line("Input limit")).toMatch(/demo\/model +150\.0K$/)
    expect(line("Last measured")).toMatch(/[^~]4\.0K +2\.7%$/)
    expect(line("Next request")).toMatch(/~5\.4K +3\.6%$/)
    expect(line("Remaining")).toMatch(/~144\.6K +96\.4%$/)
    expect(line("Latest compaction")).toContain("auto")
    const ends = ["System prompt", "Tool calls & results", "Last measured", "Remaining"].map(
      (title) => line(title).length,
    )
    expect(new Set(ends).size).toBe(1)
  } finally {
    setup.renderer.destroy()
    await task
    await server.stop()
  }
})
