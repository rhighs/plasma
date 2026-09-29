import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { Effect, FileSystem } from "effect"
import { Global } from "@supercode/util/global"
import { createEventStream, createFetch } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"
import { longSession, longSessionFetch, longSessionMessages } from "./fixture/long-session"

test("timeline lists prompts older than the loaded window, jumps to them, and prompt navigation is bound", async () => {
  await using state = await tmpdir()
  const setup = await createTestRenderer({ width: 100, height: 30, useThread: false, kittyKeyboard: true })
  setup.renderer.start()
  const requests: URL[] = []
  const calls = createFetch(longSessionFetch(longSessionMessages(30), requests), createEventStream())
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
      args: { sessionID: longSession.id },
      terminalHandoff: async () => ({ renderer: setup.renderer, mode: "dark", complete: () => {} }),
      log: () => {},
    }).pipe(Effect.provide(Global.layerWith({ state: state.path })), Effect.provide(FileSystem.layerNoop({}))),
  )
  try {
    await setup.waitForFrame((frame) => frame.includes("Reply 30"))
    expect(requests.map((url) => url.searchParams.get("limit"))).toEqual(["20"])

    setup.mockInput.pressKey("x", { ctrl: true })
    setup.mockInput.pressKey("g")
    await setup.waitForFrame((frame) => frame.includes("timeline") && frame.includes("Prompt 30"))
    await setup.waitFor(() => requests.some((url) => url.searchParams.get("type") === "user"))
    await setup.waitForFrame((frame) => !frame.includes("Loading older prompts"))
    setup.mockInput.pressKey("END")
    await setup.waitForFrame((frame) => frame.includes("Prompt 01"))

    // Selecting the oldest prompt pages history into the transcript up to it and scrolls there.
    await setup.waitFor(() =>
      requests.some((url) => url.searchParams.get("limit") === "200" && !url.searchParams.get("type")),
    )
    setup.mockInput.pressEscape()
    await setup.waitForFrame(
      (frame) => !frame.includes("timeline") && frame.includes("Prompt 01") && frame.includes("Reply 01"),
    )
    expect(setup.captureCharFrame()).not.toContain("Reply 30")

    // Default prompt navigation: <leader>] and <leader>[ move between user prompts.
    setup.mockInput.pressKey("x", { ctrl: true })
    setup.mockInput.pressKey("]")
    await setup.waitForFrame((frame) => !frame.includes("Prompt 01") && frame.includes("Prompt 02"))
    setup.mockInput.pressKey("x", { ctrl: true })
    setup.mockInput.pressKey("[")
    await setup.waitForFrame((frame) => frame.includes("Prompt 01"))
  } finally {
    setup.renderer.destroy()
    await task
    await server.stop()
  }
}, 20_000)
