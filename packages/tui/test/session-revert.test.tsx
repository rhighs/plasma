import { expect, test } from "bun:test"
import { directory, json } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"
import { createAppFixture } from "./fixture/app"

const session = {
  id: "ses_revert",
  title: "Revert fixture",
  projectID: "project",
  location: { directory },
  agent: "build",
  model: { providerID: "fixture", id: "model" },
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 100, updated: 5000 },
}

const assistant = (id: string, text: string, snapshot?: Record<string, unknown>) => ({
  id,
  type: "assistant",
  agent: session.agent,
  model: session.model,
  time: { created: 2000, completed: 3000 },
  finish: "stop",
  cost: 0,
  tokens: session.tokens,
  content: [{ type: "text", text }],
  snapshot,
})

async function render(
  revert: Record<string, unknown> | undefined,
  messages: unknown[],
  fetch?: (url: URL) => Response | undefined | Promise<Response | undefined>,
) {
  const state = await tmpdir()
  const setup = await createAppFixture({
    width: 100,
    height: 40,
    state: state.path,
    config: { animations: false, tabs: { mode: "off" }, session: { sidebar: "hide" } },
    args: { sessionID: session.id },
    fetch: async (url) => {
      const handled = await fetch?.(url)
      if (handled) return handled
      if (url.pathname === `/api/session/${session.id}`) return json({ data: { ...session, revert } })
      // Pages are newest first.
      if (url.pathname === `/api/session/${session.id}/message`)
        return json({ data: messages.toReversed(), cursor: {} })
      if (
        url.pathname === `/api/session/${session.id}/inbox` ||
        url.pathname === `/api/session/${session.id}/permission`
      )
        return json({ data: [] })
      return undefined
    },
  })
  return {
    setup,
    async [Symbol.asyncDispose]() {
      await setup[Symbol.asyncDispose]()
      await state[Symbol.asyncDispose]()
    },
  }
}

test("warns when reverted steps have file changes no checkpoint captured", async () => {
  await using fixture = await render({ messageID: "msg_0002", files: [] }, [
    { id: "msg_0000", type: "user", text: "Kept input", time: { created: 100 } },
    assistant("msg_0001", "Kept answer", { start: "tree-0", end: "tree-1", files: [] }),
    { id: "msg_0002", type: "user", text: "Reverted input", time: { created: 1000 } },
    assistant("msg_0003", "Captured step", { start: "tree-1", end: "tree-2", files: ["a.txt"] }),
    assistant("msg_0004", "Failed step", { start: "tree-2", failed: true }),
  ])

  const frame = await fixture.setup.waitForFrame((frame) => frame.includes("1 message reverted"))

  expect(frame).toContain("File changes from 1 step were not captured and were not reverted")
  expect(frame).toContain("Kept input")
  expect(frame).not.toContain("Reverted input")
})

test("lists files the revert kept because they changed after the turn", async () => {
  await using fixture = await render({ messageID: "msg_0002", files: [], conflicts: ["src/shared.ts", "notes.md"] }, [
    { id: "msg_0000", type: "user", text: "Kept input", time: { created: 100 } },
    { id: "msg_0002", type: "user", text: "Reverted input", time: { created: 1000 } },
    assistant("msg_0003", "Captured step", { start: "tree-1", end: "tree-2", files: ["src/shared.ts"] }),
  ])

  const frame = await fixture.setup.waitForFrame((frame) => frame.includes("1 message reverted"))

  expect(frame).toContain("Kept 2 files changed since the turn")
  expect(frame).toContain("src/shared.ts")
  expect(frame).toContain("notes.md")
})

test("hides only the messages at and after the boundary in transcript order", async () => {
  // The queued prompt was admitted before the steered one, so its ID sorts first although it was delivered later.
  await using fixture = await render({ messageID: "msg_0002", files: [] }, [
    { id: "msg_0001", type: "user", text: "First question", time: { created: 100 } },
    { id: "msg_0004", type: "user", text: "Steered follow-up", time: { created: 400 } },
    { id: "msg_0002", type: "user", text: "Queued follow-up", time: { created: 200 } },
  ])

  const frame = await fixture.setup.waitForFrame((frame) => frame.includes("1 message reverted"))

  expect(frame).toContain("First question")
  expect(frame).toContain("Steered follow-up")
  expect(frame).not.toContain("Queued follow-up")
})

test("runs one undo at a time", async () => {
  const stages: URL[] = []
  const staged = Promise.withResolvers<void>()
  const release = Promise.withResolvers<void>()
  await using fixture = await render(
    undefined,
    [{ id: "msg_0001", type: "user", text: "Undo me", time: { created: 100 } }],
    async (url) => {
      if (url.pathname === `/api/session/${session.id}/interrupt`) return json({ interrupted: false })
      if (url.pathname === `/api/experimental/session/${session.id}/wait`) return new Response(null, { status: 204 })
      if (url.pathname !== `/api/session/${session.id}/revert/stage`) return undefined
      stages.push(url)
      staged.resolve()
      await release.promise
      return json({ data: { messageID: "msg_0001", files: [] } })
    },
  )
  await fixture.setup.waitForFrame((frame) => frame.includes("Undo me"))

  await fixture.setup.mockInput.typeText("/undo")
  fixture.setup.mockInput.pressEnter()
  await staged.promise
  await fixture.setup.mockInput.typeText("/undo")
  fixture.setup.mockInput.pressEnter()
  await fixture.setup.renderOnce()
  await Bun.sleep(50)
  release.resolve()

  expect(stages).toHaveLength(1)
})
