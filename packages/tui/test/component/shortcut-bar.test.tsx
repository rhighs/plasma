import { expect, test } from "bun:test"
import { mkdir } from "node:fs/promises"
import path from "node:path"
import { contentRow, createAppFixture } from "../fixture/app"

import { tmpdir } from "../fixture/fixture"
import { directory, json } from "../fixture/tui-client"

const now = Date.now()
const session = {
  id: "ses_header",
  projectID: "proj_test",
  location: { directory },
  title: "Supercode Remote Implementation plan",
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: now - 1_800_000, updated: now - 240_000 },
}

async function render(width: number) {
  const state = await tmpdir()
  await mkdir(path.join(state.path, "test", "tui"), { recursive: true })
  const setup = await createAppFixture({
    width,
    state: state.path,
    args: { sessionID: session.id },
    config: { animations: false },
    fetch: (url) => {
      if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
      const id = url.pathname.match(/^\/api\/session\/([^/]+)(\/.*)?$/)
      if (id?.[1] !== session.id) return undefined
      if (id[2] === undefined) return json({ data: session })
      if (id[2] === "/message" || id[2] === "/inbox" || id[2] === "/permission") return json({ data: [], cursor: {} })
      return undefined
    },
  })
  await setup.ready
  return { setup, state }
}

/** The pane as the content area sees it: the sidebar's columns come off the front. */
const pane = (frame: string) => frame.split("\n").map(contentRow).join("\n")

/** Frames the app has to render before a dialog has read its data and drawn. */
async function draw(setup: Awaited<ReturnType<typeof createAppFixture>>, passes = 40) {
  for (let pass = 0; pass < passes; pass++) await setup.renderOnce()
}

test("the header carries the session and its actions, and a button opens what it names", async () => {
  const { setup, state } = await render(160)
  try {
    await draw(setup)
    const frame = await setup.waitForFrame((candidate) => candidate.includes("Supercode Remote"), {
      maxPasses: 80,
    })
    const content = pane(frame)
    // The title identifies the pane; the sidebar holds the tree.
    expect(content).toContain("Supercode Remote Implem")
    // Every button shows the key that does the same thing, so the row reminds rather than explains.
    expect(content).toContain("ctrl+x n new")
    expect(content).toContain("ctrl+p commands")
    expect(content).toContain("ctrl+x l sessions")
    expect(content).toContain("ctrl+x o agents")
    expect(content).toContain("ctrl+x m models")

    const at = (text: string) => {
      const line = setup
        .captureCharFrame()
        .split("\n")
        .findIndex((row) => row.includes(text))
      return { y: line, x: setup.captureCharFrame().split("\n")[line]!.indexOf(text) }
    }
    await setup.waitForVisualIdle()
    const commands = at("ctrl+p commands")
    await setup.mockMouse.click(commands.x + 2, commands.y)
    await draw(setup)
    // The palette is the command the button names.
    expect(setup.captureCharFrame()).toContain("esc close")
  } finally {
    await setup[Symbol.asyncDispose]()
    await state[Symbol.asyncDispose]()
  }
})

test("a narrow pane spends its columns on buttons, not on the title", async () => {
  const { setup, state } = await render(100)
  try {
    await draw(setup)
    const frame = await setup.waitForFrame((candidate) => candidate.includes("Supercode Remote"), {
      maxPasses: 80,
    })
    const content = pane(frame)
    expect(content).toContain("ctrl+x n new")
    // The title is the row's part that gives way: the sidebar still names the session.
    expect(content).not.toContain("Supercode Remote")
    // What no longer fits is dropped from the tail.
    expect(content).not.toContain("ctrl+x m models")
  } finally {
    await setup[Symbol.asyncDispose]()
    await state[Symbol.asyncDispose]()
  }
})
