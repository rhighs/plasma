import { expect, test } from "bun:test"
import { mkdir } from "node:fs/promises"
import path from "node:path"
import { contentRow, createAppFixture, terminalFor } from "../fixture/app"
import { tmpdir } from "../fixture/fixture"
import { directory, json } from "../fixture/tui-client"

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

async function render(width: number, existing?: Awaited<ReturnType<typeof tmpdir>>) {
  const resolved = existing ?? (await tmpdir())
  await mkdir(path.join(resolved.path, "test", "tui"), { recursive: true })
  await Bun.write(
    path.join(resolved.path, "test", "tui", "tabs.json"),
    JSON.stringify({
      global: { tabs: [], unread: {} },
      cwd: { [process.cwd()]: { tabs: [{ sessionID: parent.id }, { sessionID: other.id }], unread: {} } },
    }),
  )
  const setup = await createAppFixture({
    width,
    state: resolved.path,
    args: { sessionID: parent.id },
    config: { animations: false, tabs: { mode: "on" } },
    fetch: (url) => {
      if (url.pathname === "/api/session") return json({ data: [parent, child, other], cursor: {} })
      if (url.pathname === "/api/session/active") return json({ data: { [child.id]: { type: "running" } } })
      const id = url.pathname.match(/^\/api\/session\/([^/]+)(\/.*)?$/)
      const found = [parent, child, other].find((item) => item.id === id?.[1])
      if (!found) return undefined
      if (id?.[2] === undefined) return json({ data: found })
      if (id[2] === "/message") return json({ data: [], cursor: {} })
      if (id[2] === "/inbox" || id[2] === "/permission") return json({ data: [] })
      return undefined
    },
  })
  await setup.ready
  return { setup, state: resolved }
}

/** The column the sidebar's right edge sits in. */
const edge = (frame: string) => frame.split("\n").find((line) => line.includes("│"))?.indexOf("│") ?? -1

test("the sidebar is one tree: the session expands into its agents, other sessions sit beside it", async () => {
  const { setup, state } = await render(terminalFor(100))
  try {
    const frame = await setup.waitForFrame(
      (candidate) => candidate.includes("Child work") && candidate.includes("Other work"),
    )
    expect(frame).toContain("sessions")
    expect(frame).toContain("Parent work")
    expect(frame).toMatch(/└── . Child work/)
    // Other sessions are roots in the same tree, not a section of their own.
    expect(frame).not.toContain("other sessions")
    const lines = frame.split("\n")
    expect(lines.findIndex((line) => line.includes("Other work"))).toBeGreaterThan(
      lines.findIndex((line) => line.includes("Parent work")),
    )
    // The roster reports each agent once: the sidebar holds the tree, the composer holds none.
    expect(lines.filter((line) => line.includes("Child work"))).toHaveLength(1)
    expect(lines.map(contentRow).join("\n")).not.toContain("Parent work")
  } finally {
    await setup[Symbol.asyncDispose]()
    await state[Symbol.asyncDispose]()
  }
})

test("dragging the sidebar edge resizes it and the next run opens at that width", async () => {
  const state = await tmpdir()
  const first = await render(terminalFor(100), state)
  const before = edge(await first.setup.waitForFrame((frame) => frame.includes("Parent work")))
  try {
    await first.setup.mockMouse.drag(before, 6, before + 10, 6)
    const dragged = await first.setup.waitForFrame((frame) => edge(frame) > before)
    // The edge follows the mouse: one column per column dragged.
    expect(edge(dragged)).toBe(before + 10)
  } finally {
    await first.setup[Symbol.asyncDispose]()
  }
  const second = await render(terminalFor(100), state)
  try {
    const frame = await second.setup.waitForFrame((candidate) => candidate.includes("Parent work"))
    expect(edge(frame)).toBe(before + 10)
  } finally {
    await second.setup[Symbol.asyncDispose]()
    await state[Symbol.asyncDispose]()
  }
})

test("the sidebar steps aside below its minimum width and the roster returns above the composer", async () => {
  const { setup, state } = await render(80)
  try {
    const frame = await setup.waitForFrame((candidate) => candidate.includes("Child work"))
    expect(frame).not.toContain("other sessions")
    // The child still sits above the composer, as it did before the sidebar.
    const lines = frame.split("\n")
    const childRow = lines.findIndex((line) => line.includes("Child work"))
    const prompt = lines.findLastIndex((line) => /^\s*› /.test(line))
    expect(childRow).toBeGreaterThan(-1)
    expect(childRow).toBeLessThan(prompt)
  } finally {
    await setup[Symbol.asyncDispose]()
    await state[Symbol.asyncDispose]()
  }
})
