import { expect, test } from "bun:test"
import { TextareaRenderable } from "@opentui/core"
import { mkdir } from "node:fs/promises"
import path from "node:path"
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
const other = session("ses_other", "Other work")
const otherChild = session("ses_other_child", "Other child", other.id)

/** The roster line mentioning `text`; cursor assertions stay valid as the roster columns change. */
const rosterLine = (frame: string, text: string) => frame.split("\n").find((line) => line.includes(text)) ?? ""

async function renderSession(
  sessionID: string,
  running: string[],
  blocked?: "form",
  width = 100,
  families = false,
  queued: boolean | "control" = false,
) {
  const state = await tmpdir()
  if (families) {
    await mkdir(path.join(state.path, "test", "tui"), { recursive: true })
    await Bun.write(
      path.join(state.path, "test", "tui", "tabs.json"),
      JSON.stringify({
        global: { tabs: [], unread: {} },
        cwd: { [process.cwd()]: { tabs: [{ sessionID: parent.id }, { sessionID: other.id }], unread: {} } },
      }),
    )
  }
  const interrupts: { sessionID: string; resume: string | null }[] = []
  const messages: string[] = []
  const setup = await createAppFixture({
    width,
    state: state.path,
    args: { sessionID },
    config: { animations: false, tabs: { mode: families ? "on" : "off" } },
    fetch: (url, request) => {
      if (url.pathname === "/api/session")
        return json({ data: [parent, child, ...(families ? [other, otherChild] : [])], cursor: {} })
      if (url.pathname === "/api/session/active")
        return json({ data: Object.fromEntries(running.map((id) => [id, { type: "running" }])) })
      const id = url.pathname.match(/^\/api\/session\/([^/]+)(\/.*)?$/)
      const found = [parent, child, ...(families ? [other, otherChild] : [])].find((item) => item.id === id?.[1])
      if (!found) return undefined
      if (id?.[2] === undefined) return json({ data: found })
      if (id[2] === "/message") {
        messages.push(found.id)
        return json({ data: [], cursor: {} })
      }
      if (id[2] === "/inbox")
        return json({
          data:
            queued && found.id === sessionID
              ? [
                  {
                    id: "msg_queued",
                    sessionID: found.id,
                    time: { created: 2 },
                    type: queued === "control" ? "compaction" : "user",
                    payload: queued === "control" ? {} : { text: "Queued follow-up" },
                    delivery: "queue",
                  },
                ]
              : [],
        })
      if (id[2] === "/form")
        return json({
          data:
            blocked === "form" && found.id === sessionID
              ? [
                  {
                    id: "frm_interrupt",
                    sessionID: found.id,
                    title: "Which color?",
                    fields: [{ key: "color", type: "string", options: [{ value: "blue", label: "Blue" }] }],
                  },
                ]
              : [],
        })
      if (id[2] === "/permission") return json({ data: [] })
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

test.each([44, 120])("running child stays above the session prompt at %s columns", async (width) => {
  await using view = await renderSession(parent.id, [child.id], undefined, width)
  const frame = await view.setup.waitForFrame(
    (text) => text.includes("Child work") && /^(?:\s*│)?\s*─{20,}\s*\n(?:\s*│)?\s*› /m.test(text),
  )
  const lines = frame.split("\n")
  expect(lines.findIndex((line) => line.includes("Child work"))).toBeLessThan(
    lines.findLastIndex((line) => /^(?:\s*│)?\s*› /.test(line)),
  )
  expect(frame).not.toContain("Subagents")
  if (process.env.SUPERCODE_AGENT_SCREENSHOTS) {
    await Bun.write(`${process.env.SUPERCODE_AGENT_SCREENSHOTS}/running-child-${width}.txt`, frame)
  }
})

test("explicit focus navigates the running child without consuming prompt letters or interrupting", async () => {
  await using view = await renderSession(parent.id, [child.id])
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("Child work"))
  setup.mockInput.pressKey("x", { ctrl: true })
  setup.mockInput.pressKey("o")
  await setup.waitForFrame((frame) => rosterLine(frame, "Child work").includes("▸"))
  await setup.mockInput.typeText("draft")
  expect(setup.renderer.currentFocusedEditor?.plainText).toBe("draft")
  setup.mockInput.pressEscape()
  // The roster hint line only exists while the roster has focus.
  await setup.waitForFrame((frame) => !frame.includes("esc back"))
  expect(view.interrupts).toEqual([])
  setup.mockInput.pressKey("x", { ctrl: true })
  setup.mockInput.pressKey("o")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((frame) => frame.includes("Child session: esc to parent"))
  setup.mockInput.pressEscape()
  // The parent prompt returns: the child footer hint goes and the caret is back.
  await setup.waitForFrame((frame) => !frame.includes("Child session: esc to parent") && /^(?:\s*│)?\s*› /m.test(frame))
  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.waitForFrame((frame) => !frame.includes("draft"))
  expect(view.interrupts).toEqual([])
})

test("opening a dialog blurs the focused agents row before returning to the prompt", async () => {
  await using view = await renderSession(parent.id, [child.id])
  const setup = view.setup
  // The roster mark pulses while the child runs, so wait on the stable row text.
  await setup.waitForFrame((frame) => frame.includes("Child work"))
  setup.mockInput.pressKey("x", { ctrl: true })
  setup.mockInput.pressKey("o")
  await setup.waitForFrame((frame) => rosterLine(frame, "Child work").includes("▸"))
  setup.mockInput.pressKey("x", { ctrl: true })
  setup.mockInput.pressKey("l")
  await setup.waitForFrame((frame) => frame.includes("sessions") && frame.includes("ctrl+d delete"))
  setup.mockInput.pressEscape()
  await setup.waitForFrame((frame) => frame.includes("Child work") && !frame.includes("ctrl+d delete"))
  setup.mockInput.pressArrow("right")
  await setup.renderOnce()
  expect(rosterLine(setup.captureCharFrame(), "Child work")).not.toContain("▸")
})

test("switching tabs blurs agents so arrows stay with the new session prompt", async () => {
  await using view = await renderSession(parent.id, [child.id, otherChild.id], undefined, 100, true)
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("Child work"))
  setup.mockInput.pressKey("x", { ctrl: true })
  setup.mockInput.pressKey("o")
  await setup.waitForFrame((frame) => rosterLine(frame, "Child work").includes("▸"))
  setup.mockInput.pressKey("2", { ctrl: true })
  await setup.waitForFrame((frame) => frame.includes("Other child"))
  expect(rosterLine(setup.captureCharFrame(), "Other child")).not.toContain("▸")
  setup.mockInput.pressArrow("right")
  await setup.renderOnce()
  expect(rosterLine(setup.captureCharFrame(), "Other child")).not.toContain("▸")
})

test("Ctrl+C interrupts a running session with resume disabled even when the prompt is not focused; Escape does not", async () => {
  await using view = await renderSession(parent.id, [parent.id])
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("ctrl+c interrupt"))
  await setup.waitFor(() => setup.renderer.currentFocusedEditor instanceof TextareaRenderable)
  const prompt = setup.renderer.currentFocusedEditor
  if (!(prompt instanceof TextareaRenderable)) throw new Error("expected the session prompt")
  prompt.insertText("keep this draft")
  prompt.blur()
  await setup.renderOnce()
  expect(setup.renderer.currentFocusedEditor).toBeNull()

  setup.mockInput.pressEscape()
  await setup.renderOnce()
  expect(view.interrupts).toHaveLength(0)
  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.waitFor(() => view.interrupts.length === 1)
  expect(view.interrupts).toEqual([{ sessionID: parent.id, resume: "false" }])
  await setup.waitForFrame((frame) => frame.includes("ctrl+c interrupting"))

  // Pressing again while the stop settles only repeats the idempotent request.
  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.renderOnce()
  await Bun.sleep(50)
  expect(view.interrupts.every((item) => item.sessionID === parent.id && item.resume === "false")).toBe(true)
  expect(view.interrupts.length).toBeLessThanOrEqual(2)
  const frame = await setup.waitForFrame((frame) => frame.includes("ctrl+c interrupting"), { maxPasses: 100 })
  expect(frame).toContain("ctrl+c interrupting")
  expect(frame).not.toContain("Interrupt failed")
  expect(prompt.plainText).toBe("keep this draft")

  view.idle(parent.id)
  await setup.waitForFrame((frame) => !frame.includes("ctrl+c interrupt"))
}, 15_000)

test("Ctrl+C interrupts a running session even while slash completion is visible", async () => {
  await using view = await renderSession(parent.id, [parent.id])
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("ctrl+c interrupt"))
  await setup.waitFor(() => setup.renderer.currentFocusedEditor instanceof TextareaRenderable)
  await setup.mockInput.typeText("/ses")
  await setup.waitForFrame((frame) => frame.includes("/ses"))
  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.waitFor(() => view.interrupts.length === 1, { maxPasses: 100 })
  expect(view.interrupts).toEqual([{ sessionID: parent.id, resume: "false" }])
  await setup.waitForFrame((frame) => frame.includes("ctrl+c interrupting"))
})

test("Ctrl+C in a running subagent view interrupts that subagent; Escape still navigates back", async () => {
  await using view = await renderSession(child.id, [child.id])
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("Child session: esc to parent, ctrl+c to interrupt"), {
    maxPasses: 100,
  })
  await setup.waitFor(() => view.messages.includes(child.id), { maxPasses: 100 })

  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.waitFor(() => view.interrupts.length === 1, { maxPasses: 100 })
  expect(view.interrupts).toEqual([{ sessionID: child.id, resume: "false" }])
  await setup.renderOnce()
  expect(view.messages).not.toContain(parent.id)

  // Once the subagent is idle, Esc returns to the parent session as before.
  view.idle(child.id)
  await setup.renderOnce()
  setup.mockInput.pressEscape()
  await setup.waitFor(() => view.messages.includes(parent.id), { maxPasses: 100 })
  expect(view.interrupts).toHaveLength(1)
})

test("Ctrl+C interrupts the current running session through a dialog; Escape only closes it", async () => {
  await using view = await renderSession(parent.id, [parent.id])
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("ctrl+c interrupt"))

  setup.mockInput.pressKey("x", { ctrl: true })
  setup.mockInput.pressKey("l")
  await setup.waitForFrame((frame) => frame.includes("sessions") && frame.includes("ctrl+d delete"))
  setup.mockInput.pressEscape()
  await setup.waitForFrame((frame) => !frame.includes("ctrl+d delete"))
  expect(view.interrupts).toHaveLength(0)

  setup.mockInput.pressKey("x", { ctrl: true })
  setup.mockInput.pressKey("l")
  await setup.waitForFrame((frame) => frame.includes("sessions") && frame.includes("ctrl+d delete"))
  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.waitFor(() => view.interrupts.length === 1)
  expect(view.interrupts).toEqual([{ sessionID: parent.id, resume: "false" }])
  expect(setup.captureCharFrame()).toContain("ctrl+d delete")
  view.idle(parent.id)
  await setup.waitForFrame((frame) => !frame.includes("current running"))
  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.waitForFrame((frame) => !frame.includes("ctrl+d delete"))
  expect(view.interrupts).toHaveLength(1)
}, 15_000)

test("Ctrl+C interrupts a running session while its form replaces the composer", async () => {
  await using view = await renderSession(parent.id, [parent.id], "form")
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("which color?"))
  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.waitFor(() => view.interrupts.length === 1)
  expect(view.interrupts).toEqual([{ sessionID: parent.id, resume: "false" }])
}, 15_000)

test("Ctrl+C through a form requests continuation when a prompt is queued", async () => {
  await using view = await renderSession(parent.id, [parent.id], "form", 100, false, true)
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("which color?"))
  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.waitFor(() => view.interrupts.length === 1)
  expect(view.interrupts).toEqual([{ sessionID: parent.id, resume: "true" }])
}, 15_000)

test("Ctrl+C through a form never requests continuation for a queued control item", async () => {
  await using view = await renderSession(parent.id, [parent.id], "form", 100, false, "control")
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("which color?"))
  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.waitFor(() => view.interrupts.length === 1)
  expect(view.interrupts).toEqual([{ sessionID: parent.id, resume: "false" }])
}, 15_000)

test("Ctrl+C through a dialog requests continuation when a prompt is queued and a repeat stays idempotent", async () => {
  await using view = await renderSession(parent.id, [parent.id], undefined, 100, false, true)
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("ctrl+c interrupt"))
  setup.mockInput.pressKey("x", { ctrl: true })
  setup.mockInput.pressKey("l")
  await setup.waitForFrame((frame) => frame.includes("sessions") && frame.includes("ctrl+d delete"))
  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.waitFor(() => view.interrupts.length === 1)
  expect(view.interrupts).toEqual([{ sessionID: parent.id, resume: "true" }])
  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.renderOnce()
  await Bun.sleep(50)
  expect(view.interrupts.every((item) => item.resume === "true")).toBe(true)
  expect(view.interrupts.length).toBeLessThanOrEqual(2)
}, 15_000)

test("Ctrl+C through a dialog does not continue for a queued control item", async () => {
  await using view = await renderSession(parent.id, [parent.id], undefined, 100, false, "control")
  const setup = view.setup
  await setup.waitForFrame((frame) => frame.includes("ctrl+c interrupt"))
  setup.mockInput.pressKey("x", { ctrl: true })
  setup.mockInput.pressKey("l")
  await setup.waitForFrame((frame) => frame.includes("sessions") && frame.includes("ctrl+d delete"))
  setup.mockInput.pressKey("c", { ctrl: true })
  await setup.waitFor(() => view.interrupts.length === 1)
  expect(view.interrupts).toEqual([{ sessionID: parent.id, resume: "false" }])
}, 15_000)
