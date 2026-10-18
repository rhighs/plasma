import { expect, test } from "bun:test"
import type { SessionMessageAssistantTool, SessionMessageInfo } from "@supercode/client"
import { createAppFixture } from "./fixture/app"
import { directory, json } from "./fixture/tui-client"

const model = { id: "fixture", providerID: "fixture" }
const done = { created: 1, ran: 1, completed: 2 }

const write = (id: string, path: string, content: string): SessionMessageAssistantTool => ({
  type: "tool",
  id,
  name: "write",
  state: { status: "completed", input: { path, content }, content: [{ type: "text", text: "" }], metadata: {} },
  time: done,
})

const session = {
  id: "ses_write_preview",
  title: "Write preview",
  projectID: "proj_test",
  location: { directory },
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 0, updated: 0 },
}

async function open(width: number, content: string) {
  const history: SessionMessageInfo[] = [
    { type: "user", id: "u1", text: "Ship the notes", time: { created: 0 } },
    {
      type: "assistant",
      id: "a1",
      agent: "build",
      model,
      finish: "stop",
      time: { created: 1, completed: 2 },
      content: [write("w1", "notes.md", content)],
    },
  ]
  const app = await createAppFixture({
    width,
    height: 40,
    // The block preview renders inline only at high verbosity; below it the write is a one-line cell.
    config: { animations: false, tabs: { enabled: false }, session: { verbosity: "high" } },
    args: { sessionID: session.id },
    fetch: (url) => {
      if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
      if (url.pathname === "/api/session/active") return json({ data: { [session.id]: {} } })
      if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
      if (url.pathname === `/api/session/${session.id}/message`) return json({ data: history.toReversed(), cursor: {} })
      if (
        url.pathname === `/api/session/${session.id}/inbox` ||
        url.pathname === `/api/session/${session.id}/permission`
      )
        return json({ data: [] })
      return undefined
    },
  })
  await app.ready
  return app
}

// The first non-space column of a frame row: the transcript gutter every row shares.
const column = (line: string) => line.length - line.trimStart().length
const at = (frame: string, text: string) => frame.split("\n").findIndex((line) => line.includes(text))
const row = (frame: string, text: string) => frame.split("\n")[at(frame, text)]!
const loaded = (frame: string) => frame.includes("ctrl+c interrupt") && frame.includes("# Wrote notes.md")

test.each([80, 120])(
  "a completed write block starts at the transcript gutter at %i columns",
  async (width) => {
    await using app = await open(width, ["export const alpha = 1", "export const gamma = 3"].join("\n"))
    const frame = await app.waitForFrame(loaded)

    // The block header and its first code line hold the same column as a plain transcript row beside them.
    const asked = row(frame, "Ship the notes")
    expect(column(row(frame, "# Wrote notes.md"))).toBe(column(asked))
    expect(column(row(frame, "export const alpha = 1"))).toBe(column(asked))
  },
  60_000,
)

// A wrapped preview reads as extra source lines and would break any gutter aligned beside it; one
// source line must stay one frame row, cut at the block's right edge.
test("a long line truncates instead of wrapping into the rows below", async () => {
  const long = `export const labels = "${Array.from({ length: 12 }, (_, index) => `segment_${index}`).join(" ")}"`
  await using app = await open(80, ["export const alpha = 1", long, "export const gamma = 3"].join("\n"))
  const frame = await app.waitForFrame(loaded)
  const rows = frame.split("\n")
  const start = at(frame, "export const labels")
  expect(start).toBeGreaterThan(-1)
  // The next row is the next line of the file, not a continuation of the long one.
  expect(rows[start + 1]!.trim()).toBe("export const gamma = 3")
  // The clipped tail never lands anywhere in the preview.
  expect(frame).not.toContain("segment_11")
  // A long row keeps the gutter like every other row, and runs to the block's right edge.
  expect(column(rows[start]!)).toBe(column(row(frame, "export const alpha = 1")))
  expect(rows[start]!.trimEnd().length).toBe(80 - 2)
}, 60_000)

test("a 250-line write keeps the 200-line preview and its affordance", async () => {
  const content = Array.from(
    { length: 250 },
    (_, index) => `const line_${String(index + 1).padStart(3, "0")} = ${index + 1}`,
  ).join("\n")
  await using app = await open(80, content)
  await app.waitForFrame((frame) => frame.includes("more lines, click to show all"), { maxPasses: 200 })
  await app.waitForVisualIdle({ quietFrames: 3 })

  const frame = app.captureCharFrame()
  const rows = frame.split("\n")
  const more = at(frame, "more lines, click to show all")
  // The preview stops after line 200 and counts the 50 it hides.
  const shown = rows.slice(0, more).filter((line) => line.includes("const line_"))
  expect(shown.at(-1)!.trim()).toBe("const line_200 = 200")
  expect(frame).toContain("… 50 more lines, click to show all")
  expect(frame).not.toContain("const line_250 = 250")

  await app.mockMouse.click(rows[more]!.indexOf("…") + 2, more)
  await app.waitForFrame((frame) => frame.includes("Show fewer lines"), { maxPasses: 200 })
  await app.waitForVisualIdle({ quietFrames: 3 })
  const expanded = app.captureCharFrame()
  expect(expanded).toContain("const line_250 = 250")

  const full = expanded.split("\n")
  const fewer = at(expanded, "Show fewer lines")
  await app.mockMouse.click(full[fewer]!.indexOf("Show") + 2, fewer)
  await app.waitForFrame((frame) => frame.includes("… 50 more lines"), { maxPasses: 200 })
  expect(app.captureCharFrame()).not.toContain("const line_250 = 250")
}, 60_000)
