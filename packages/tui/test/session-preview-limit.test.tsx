import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { DiffRenderable, type Renderable } from "@opentui/core"
import { Effect, FileSystem } from "effect"
import { Global } from "@supercode/util/global"
import type { SessionMessageInfo } from "@supercode/client"
import { createEventStream, createFetch, directory, json } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"

test("a large edit diff mounts a bounded preview until the reader asks for all of it", async () => {
  await using state = await tmpdir()
  const setup = await createTestRenderer({ width: 100, height: 40, useThread: false, kittyKeyboard: true })
  setup.renderer.start()
  const session = {
    id: "ses_preview",
    title: "Preview",
    projectID: "proj_test",
    location: { directory },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
  }
  const added = Array.from({ length: 2_000 }, (_, index) => `+generated line ${index}`)
  const patch = `--- a/big.ts\n+++ b/big.ts\n@@ -1,1 +1,2001 @@\n context\n${added.join("\n")}\n`
  const messages: SessionMessageInfo[] = [
    { type: "user", id: "msg_user", text: "Generate it", time: { created: 0 } },
    {
      type: "assistant",
      id: "msg_answer",
      agent: "build",
      model: { providerID: "fixture", id: "fixture" },
      finish: "stop",
      time: { created: 1, completed: 2 },
      content: [
        {
          type: "tool",
          id: "call_edit",
          name: "edit",
          time: { created: 1, completed: 2 },
          state: {
            status: "completed",
            input: { path: "big.ts" },
            content: [{ type: "text", text: "Edited big.ts" }],
            metadata: { files: [{ type: "update", file: "big.ts", patch, additions: 2_000, deletions: 0 }] },
          },
        },
      ],
    },
  ]
  const calls = createFetch((url) => {
    if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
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
      config: { get: async () => ({ animations: false, tabs: { enabled: false } }), update: async () => ({}) },
      packages: { prepare: async () => ({ directory: "" }) },
      args: { sessionID: session.id },
      terminalHandoff: async () => ({ renderer: setup.renderer, mode: "dark", complete: () => {} }),
      log: () => {},
    }).pipe(Effect.provide(Global.layerWith({ state: state.path })), Effect.provide(FileSystem.layerNoop({}))),
  )
  const diffLines = () => {
    const find = (node: Renderable): DiffRenderable[] =>
      node instanceof DiffRenderable ? [node] : node.getChildren().flatMap(find)
    return find(setup.renderer.root).reduce((total, node) => total + node.diff.split("\n").length, 0)
  }
  try {
    await setup.waitForFrame((frame) => frame.includes("• Edited big.ts (+2000 -0)"))
    await setup.waitForVisualIdle({ quietFrames: 3 })
    expect(diffLines()).toBe(0)
    const cell = setup.captureCharFrame()
    const row = cell.split("\n").findIndex((text) => text.includes("Edited big.ts"))
    await setup.mockMouse.click(cell.split("\n")[row]!.indexOf("Edited") + 2, row)
    const frame = await setup.waitForFrame((frame) => frame.includes("more lines, click to show all"))
    expect(frame).toContain("… 1.8K more lines, click to show all")
    expect(diffLines()).toBeLessThan(260)

    const line = frame.split("\n").findIndex((text) => text.includes("more lines, click to show all"))
    await setup.mockMouse.click(frame.split("\n")[line]!.indexOf("…") + 2, line)
    await setup.waitForFrame((frame) => frame.includes("Show fewer lines"))
    expect(diffLines()).toBeGreaterThan(2_000)
  } finally {
    setup.renderer.destroy()
    await task
    await server.stop()
  }
}, 30_000)
