import { expect, test } from "bun:test"
import { InputRenderable } from "@opentui/core"
import { createTestRenderer } from "@opentui/core/testing"
import { Effect, FileSystem } from "effect"
import type { SessionMessageInfo } from "@supercode/client"
import { Global } from "@supercode/util/global"
import { createEventStream, createFetch } from "./fixture/tui-client"
import { contentRow, terminalFor } from "./fixture/app"
import { tmpdir } from "./fixture/fixture"
import { longSession, longSessionFetch, longSessionMessages } from "./fixture/long-session"

const marked = (frame: string, text: string) =>
  frame.split("\n").some((line) => contentRow(line).startsWith("  ┃") && line.includes(text))

async function open(messages: SessionMessageInfo[]) {
  const state = await tmpdir()
  const setup = await createTestRenderer({ width: terminalFor(100), height: 30, useThread: false, kittyKeyboard: true })
  setup.renderer.start()
  const calls = createFetch(longSessionFetch(messages, []), createEventStream())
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
  const search = async (query: string, matches: string) => {
    setup.mockInput.pressKey("x", { ctrl: true })
    setup.mockInput.pressKey("f")
    await setup.waitForFrame((frame) => frame.includes("search session"), { maxPasses: 100 })
    await setup.waitFor(() => setup.renderer.currentFocusedRenderable instanceof InputRenderable)
    await setup.mockInput.typeText(query)
    await setup.waitForFrame((frame) => frame.includes(matches) && !frame.includes("indexing older messages"), {
      maxPasses: 100,
    })
  }
  return {
    setup,
    search,
    async [Symbol.asyncDispose]() {
      setup.renderer.destroy()
      await task
      await server.stop()
      await state[Symbol.asyncDispose]()
    },
  }
}

test("search finds replies and tool output outside the loaded window, jumps to them and steps between matches", async () => {
  await using app = await open(
    longSessionMessages(30, (index) => {
      if (index === 4) return [{ type: "text", text: "Found the needle in the reply." }]
      if (index !== 2) return []
      return [
        {
          type: "tool",
          id: "call_grep",
          name: "grep",
          time: { created: 21, completed: 22 },
          state: {
            status: "completed",
            input: { pattern: "haystack-marker" },
            content: [{ type: "text", text: "src/a.ts:1: needle-in-haystack" }],
          },
        },
      ]
    }),
  )
  const { setup } = app
  await setup.waitForFrame((frame) => frame.includes("Reply 30"), { maxPasses: 100 })

  await app.search("needle", "2 matches")
  expect(setup.captureCharFrame()).toContain("needle-in-haystack")

  // The newest match is selected first: the reply in pair 5, paged into the transcript on demand.
  await setup.waitForFrame((frame) => frame.includes("Reply 05"), { maxPasses: 100 })
  setup.mockInput.pressArrow("down")
  setup.mockInput.pressEnter()
  // The grep output match sits in a collapsed exploration group, which opens for the jump; the match is marked.
  await setup.waitForFrame(
    (frame) =>
      !frame.includes("search session") && marked(frame, 'Grep "haystack-marker"') && frame.includes("Reply 03"),
    { maxPasses: 100 },
  )
  expect(setup.captureCharFrame()).not.toContain("Reply 30")

  // F3 steps to the next match in list order, wrapping to the newest one.
  setup.mockInput.pressKey("F3")
  await setup.waitForFrame(
    (frame) => marked(frame, "Found the needle in the reply.") && !marked(frame, 'Grep "haystack-marker"'),
    { maxPasses: 100 },
  )
}, 30_000)

test("a match inside a hidden thought opens its group and shows the body", async () => {
  await using app = await open(
    longSessionMessages(30, (index) =>
      index === 29
        ? [
            {
              type: "reasoning",
              text: "**Reasoning title**\n\nThe reasoning needle sits here.",
              time: { created: 291, completed: 292 },
            },
          ]
        : [],
    ),
  )
  const { setup } = app
  await setup.waitForFrame((frame) => frame.includes("Reply 30"), { maxPasses: 100 })

  // The finished thought keeps no strip row and no body in the transcript.
  expect(setup.captureCharFrame()).not.toContain("Thought")
  expect(setup.captureCharFrame()).not.toContain("Reasoning title")
  expect(setup.captureCharFrame()).not.toContain("reasoning needle")

  await app.search("reasoning needle", "1 match")
  setup.mockInput.pressEnter()
  await setup.waitForFrame(
    (frame) => !frame.includes("search session") && frame.includes("The reasoning needle sits here."),
    { maxPasses: 100 },
  )
}, 30_000)

test("stepping away from a match keeps the matched tool row expanded", async () => {
  await using app = await open(
    longSessionMessages(30, (index) =>
      index === 28
        ? [
            { type: "text", text: "Looking for the needle first." },
            {
              type: "tool",
              id: "call_publish",
              name: "publish",
              time: { created: 281, completed: 282 },
              state: {
                status: "completed",
                input: { channel: "beta" },
                content: [{ type: "text", text: "needle-in-publish-output" }],
              },
            },
          ]
        : [],
    ),
  )
  const { setup } = app
  await setup.waitForFrame((frame) => frame.includes("Reply 30"), { maxPasses: 100 })

  await app.search("needle", "2 matches")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((frame) => !frame.includes("search session") && marked(frame, "publish"), { maxPasses: 100 })
  await setup.waitForVisualIdle({ quietFrames: 3 })

  const lines = setup.captureCharFrame().split("\n")
  const row = lines.findIndex((line) => contentRow(line).startsWith("  ┃") && line.includes("publish"))
  await setup.mockMouse.click(lines[row].indexOf("publish"), row)
  await setup.waitForFrame((frame) => marked(frame, "publish") && frame.includes("needle-in-publish-output"), {
    maxPasses: 100,
  })

  setup.mockInput.pressKey("F3")
  await setup.waitForFrame((frame) => marked(frame, "Looking for the needle first.") && !marked(frame, "publish"), {
    maxPasses: 100,
  })
  await setup.waitForVisualIdle({ quietFrames: 3 })
  expect(setup.captureCharFrame()).toContain("needle-in-publish-output")
}, 30_000)
