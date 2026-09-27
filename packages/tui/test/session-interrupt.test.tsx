import { expect, test } from "bun:test"
import { TextareaRenderable } from "@opentui/core"
import { createAppFixture } from "./fixture/app"
import { tmpdir } from "./fixture/fixture"
import { directory, json } from "./fixture/tui-client"

const session = (id: string, title: string, parentID?: string) => ({
  id,
  projectID: "proj_test",
  location: { directory },
  title,
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 1, updated: 1 },
  ...(parentID ? { parentID } : {}),
})

const parent = session("ses_parent", "Parent work")
const child = session("ses_child", "Child work", parent.id)

async function renderSession(sessionID: string, running: string[]) {
  const state = await tmpdir()
  const interrupts: { sessionID: string; resume: string | null }[] = []
  const messages: string[] = []
  const setup = await createAppFixture({
    width: 100,
    state: state.path,
    args: { sessionID },
    config: { animations: false, tabs: { mode: "off" } },
    fetch: (url, request) => {
      if (url.pathname === "/api/session") return json({ data: [parent, child], cursor: {} })
      if (url.pathname === "/api/session/active")
        return json({ data: Object.fromEntries(running.map((id) => [id, { type: "running" }])) })
      const id = url.pathname.match(/^\/api\/session\/([^/]+)(\/.*)?$/)
      const found = [parent, child].find((item) => item.id === id?.[1])
      if (!found) return undefined
      if (id?.[2] === undefined) return json({ data: found })
      if (id[2] === "/message") {
        messages.push(found.id)
        return json({ data: [], cursor: {} })
      }
      if (id[2] === "/inbox" || id[2] === "/permission") return json({ data: [] })
      if (id[2] === "/interrupt" && request.method === "POST") {
        interrupts.push({ sessionID: found.id, resume: url.searchParams.get("resume") })
        return json({ interrupted: interrupts.length === 1 })
      }
      return undefined
    },
  })
  await setup.ready
  return {
    setup,
    interrupts,
    messages,
    idle: (id: string) =>
      setup.events.emit({
        id: `evt_idle_${id}`,
        created: 2,
        type: "session.execution.interrupted",
        durable: { aggregateID: id, seq: 1, version: 1 },
        data: { sessionID: id, reason: "user" },
      }),
    async [Symbol.asyncDispose]() {
      await setup[Symbol.asyncDispose]()
      await state[Symbol.asyncDispose]()
    },
  }
}

test("one Esc interrupts a running session with resume disabled even when the prompt is not focused", async () => {
  await using view = await renderSession(parent.id, [parent.id])
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("esc interrupt"))
  await setup.waitFor(() => setup.renderer.currentFocusedEditor instanceof TextareaRenderable)
  const prompt = setup.renderer.currentFocusedEditor
  if (!(prompt instanceof TextareaRenderable)) throw new Error("expected the session prompt")
  prompt.insertText("keep this draft")
  prompt.blur()
  await setup.renderOnce()
  expect(setup.renderer.currentFocusedEditor).toBeNull()

  setup.mockInput.pressEscape()
  await setup.waitFor(() => view.interrupts.length === 1)
  expect(view.interrupts).toEqual([{ sessionID: parent.id, resume: "false" }])
  await setup.waitForFrame((frame) => frame.includes("esc interrupting"))

  // Pressing again while the stop settles only repeats the idempotent request.
  setup.mockInput.pressEscape()
  await setup.renderOnce()
  await Bun.sleep(50)
  expect(view.interrupts.every((item) => item.sessionID === parent.id && item.resume === "false")).toBe(true)
  expect(view.interrupts.length).toBeLessThanOrEqual(2)
  const frame = setup.captureCharFrame()
  expect(frame).toContain("esc interrupting")
  expect(frame).not.toContain("Interrupt failed")
  expect(prompt.plainText).toBe("keep this draft")

  view.idle(parent.id)
  await setup.waitForFrame((frame) => !frame.includes("esc interrupt"))
})

test("Esc in a running subagent view interrupts that subagent before leaving it", async () => {
  await using view = await renderSession(child.id, [child.id])
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("Subagents") && frame.includes("Running"), { maxPasses: 100 })
  await setup.waitFor(() => view.messages.includes(child.id), { maxPasses: 100 })

  setup.mockInput.pressEscape()
  await setup.waitFor(() => view.interrupts.length === 1, { maxPasses: 100 })
  expect(view.interrupts).toEqual([{ sessionID: child.id, resume: "false" }])
  await setup.renderOnce()
  expect(view.messages).not.toContain(parent.id)

  // Once the subagent is idle, Esc returns to the parent session as before.
  view.idle(child.id)
  await setup.waitForFrame((frame) => !frame.includes("Running"), { maxPasses: 100 })
  setup.mockInput.pressEscape()
  await setup.waitFor(() => view.messages.includes(parent.id), { maxPasses: 100 })
  expect(view.interrupts).toHaveLength(1)
})
