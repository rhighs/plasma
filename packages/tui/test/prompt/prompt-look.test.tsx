import { expect, test } from "bun:test"
import { directory, json } from "../fixture/tui-client"
import { tmpdir } from "../fixture/fixture"
import { createAppFixture } from "../fixture/app"
import { terminalFor } from "../fixture/app"
import { ULTRACODE_GLOW_INTERVAL } from "../../src/prompt/ultracode"

async function setupApp(
  width: number,
  dir: string,
  agents = ["build", "plan"],
  metadata: Record<string, unknown> = {},
  animations = false,
) {
  const location = { directory, project: { id: "project", directory, canonical: directory } }
  const session = {
    id: `ses_${crypto.randomUUID()}`,
    projectID: "project",
    title: "Prompt look fixture",
    agent: "build",
    model: { providerID: "demo", id: "opus" },
    location: { directory },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
    metadata,
  }
  const setup = await createAppFixture({
    width,
    height: 24,
    state: dir,
    config: { animations, keybinds: { "agent.cycle": "f6" } },
    args: { sessionID: session.id },
    fetch: async (url) => {
      if (url.pathname === "/api/location") return json(location)
      if (url.pathname === "/api/agent")
        return json({ location, data: agents.map((id) => ({ id, mode: "primary", hidden: false, permissions: [] })) })
      if (url.pathname === "/api/provider") return json({ location, data: [{ id: "demo", name: "Demo" }] })
      if (url.pathname === "/api/model")
        return json({
          location,
          data: [
            {
              id: "opus",
              providerID: "demo",
              name: "opus-4",
              variants: [],
              cost: [],
              time: { released: 0 },
              limit: { context: 100_000 },
            },
          ],
        })
      if (url.pathname === "/api/command")
        return json({
          location,
          data: [
            { name: "review", description: "Review the input" },
            { name: "github:triage", description: "Triage an issue" },
          ],
        })
      if (url.pathname === "/api/skill")
        return json({ location, data: [{ id: "tdd", description: "Test first", location: "/skills/tdd" }] })
      if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
      if (url.pathname === `/api/session/${session.id}/message`)
        return json({
          data: [
            {
              id: "msg_usage",
              type: "assistant",
              agent: "build",
              model: session.model,
              time: { created: 1 },
              content: [{ type: "text", text: "done" }],
              tokens: { input: 31_000, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
            },
          ],
          cursor: {},
        })
      if (/^\/api\/session\/[^/]+\/(agent|model)$/.test(url.pathname)) return new Response(null, { status: 204 })
      if (/^\/api\/session\/[^/]+\/prompt$/.test(url.pathname))
        return Bun.sleep(1000).then(() => new Response(null, { status: 204 }))
      if (/^\/api\/session\/[^/]+\/(message|inbox|permission)$/.test(url.pathname))
        return json({ data: [], cursor: {} })
    },
  })
  return setup
}

/** A row inside the content area: the session sidebar's border is left of everything else. */
const inside = (line: string | undefined) => (line ?? "").slice((line ?? "").indexOf("│") + 1)

function lastLines(frame: string, n: number) {
  return frame.trimEnd().split("\n").slice(-n).join("\n")
}

// The prompt paints the keyword with one extmark per character, so its row
// holds single-character spans. Read the colour at a character offset rather
// than looking for one span that contains the whole word: the only such span is
// the status line's keyword label, which is not the glow.
async function promptKeywordColours(setup: Awaited<ReturnType<typeof setupApp>>) {
  const keyword = "ultracode"
  await setup.renderOnce()
  const line = setup.captureSpans().lines.find((item) =>
    item.spans
      .map((span) => span.text)
      .join("")
      .includes("ultracode build this"),
  )
  if (!line) throw new Error("the prompt row with the ultracode keyword is not on screen")
  const text = line.spans.map((span) => span.text).join("")
  const offset = text.indexOf(keyword)
  const colourAt = (position: number) => {
    let cursor = 0
    for (const span of line.spans) {
      const start = cursor
      cursor += span.text.length
      if (position >= start && position < cursor) return span.fg.toInts().join(",")
    }
    return undefined
  }
  return {
    keyword: Array.from({ length: keyword.length }, (_, index) => colourAt(offset + index)),
    plain: colourAt(text.indexOf("build")),
  }
}

for (const width of [80, 120]) {
  test(`prompt is a bare line between rules with one status line at ${width} columns`, async () => {
    await using state = await tmpdir()
    await using setup = await setupApp(terminalFor(width), state.path)
    await setup.ready
    const frame = await setup.waitForFrame((f) => f.includes("opus-4 · Demo │ ctx"), { maxPasses: 400 })
    if (process.env.PROMPT_FRAMES) console.log(`--- ${width} idle ---\n${lastLines(frame, 6)}`)
    expect(frame).not.toContain("Build")
    const line = frame.split("\n").find((item) => item.includes("opus-4 · Demo │ ctx"))!
    expect(line).toMatch(/opus-4 · Demo │ ctx (▰{3}▱{7} )?31% 31k\/100k │ .*packages\/tui main/)
    expect(line.trimEnd().endsWith("packages/tui main")).toBe(true)
    const lines = frame.split("\n")
    const idx = lines.indexOf(line)
    // Read the prompt's own columns: the session sidebar draws its own footer rules beside them.
    expect(inside(lines[idx - 1])).toMatch(/^\s*─{20,}\s*$/)
    // No deterministic placeholder: the prompt stays blank until a suggestion arrives.
    expect(inside(lines[idx - 2])).toMatch(/^\s*›\s*$/)
    expect(inside(lines[idx - 3])).toMatch(/^\s*─{20,}\s*$/)
    // Nothing renders under the status line: no command hints, no failure rows. The header row at
    // the top of the pane is where the session's actions show their keys; the prompt block stays bare.
    expect(inside(lines[idx + 1]).trim()).toBe("")
    expect(lastLines(frame, 6)).not.toContain("ctrl+p commands")
    expect(lastLines(frame, 6)).not.toContain("mcp servers")
    expect(frame).not.toContain("┃")
    expect(frame).not.toContain("▀")
    expect(line.length).toBeLessThanOrEqual(terminalFor(width))

    setup.mockInput.pressKey("F6")
    const plan = await setup.waitForFrame((f) => f.includes("Plan"), { maxPasses: 200 })
    if (process.env.PROMPT_FRAMES) console.log(`--- ${width} plan ---\n${lastLines(plan, 6)}`)
  })
}

test("prompt highlights a known slash command and flags an unknown one", async () => {
  await using state = await tmpdir()
  await using setup = await setupApp(100, state.path)
  await setup.ready
  await setup.waitForFrame((f) => /^(?:\s*│)?\s*› /m.test(f), { maxPasses: 400 })

  await setup.mockInput.typeText("/")
  const popup = await setup.waitForFrame((f) => f.includes("/agents") && f.includes("harness"), { maxPasses: 200 })
  if (process.env.PROMPT_FRAMES) console.log(`--- popup ---\n${popup}`)
  const row = async (query: string, name: string) => {
    await setup.mockInput.typeText(query)
    const frame = await setup.waitForFrame(
      (f) => f.split("\n").some((item) => item.includes(name) && !item.trimStart().startsWith("›")),
      {
        maxPasses: 200,
      },
    )
    for (let i = 0; i < query.length; i++) setup.mockInput.pressBackspace()
    return frame.split("\n").find((item) => item.includes(name) && !item.trimStart().startsWith("›"))!
  }
  expect(await row("revi", "/review")).toMatch(/Review the input\s+command\s/)
  expect(await row("triag", "/github:triage")).toMatch(/\s+mcp\s/)
  expect(await row("td", "@tdd")).toMatch(/\s+skill\s/)
  await setup.mockInput.typeText("review now")
  const known = await setup.waitForFrame((f) => f.includes("/review now"), { maxPasses: 200 })
  const spans = setup.captureSpans().lines.flatMap((item) => item.spans)
  const command = spans.find((span) => span.text.startsWith("/review"))!
  const rest = spans.find((span) => span.text.includes("now") && !span.text.startsWith("/review"))
  expect(command.text.startsWith("/review ")).toBe(false)
  expect(command.fg.toInts()).not.toEqual(rest?.fg.toInts())
  expect(known).not.toContain("unknown command")

  for (let i = 0; i < "/review now".length; i++) setup.mockInput.pressBackspace()
  await setup.mockInput.typeText("/nope fix it")
  const unknown = await setup.waitForFrame((f) => f.includes("unknown command · sent as text"), { maxPasses: 200 })
  if (process.env.PROMPT_FRAMES) console.log(`--- unknown ---\n${lastLines(unknown, 6)}`)
  expect(unknown).not.toContain("No provider selected")
  setup.mockInput.pressEscape()
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Unknown command /nope — sent as text"), { maxPasses: 200 })
}, 15_000)

test("prompt puts the ultracode keyword on the status line", async () => {
  await using state = await tmpdir()
  await using setup = await setupApp(terminalFor(120), state.path)
  await setup.ready
  await setup.waitForFrame((f) => f.includes("opus-4 · Demo │ ctx"), { maxPasses: 400 })

  await setup.mockInput.typeText("ultracode build this")
  const frame = await setup.waitForFrame((f) => f.includes("ultracode · alt+u to ignore"), { maxPasses: 200 })
  if (process.env.PROMPT_FRAMES) console.log(`--- ultracode ---\n${lastLines(frame, 6)}`)
  expect(frame).toContain("ultracode build this")

  // The keyword rides the status line: the prompt block keeps its three rows.
  const lines = frame.split("\n")
  const prompt = lines.findIndex((line) => line.includes("ultracode build this"))
  expect(inside(lines[prompt + 1])).toMatch(/^\s*─{20,}\s*$/)
  expect(lines[prompt + 2]).toContain("ultracode · alt+u to ignore")

  const keyword = "ultracode"
  const line = setup.captureSpans().lines.find((item) =>
    item.spans
      .map((span) => span.text)
      .join("")
      .includes("ultracode build this"),
  )!
  const text = line.spans.map((span) => span.text).join("")
  const offset = text.indexOf(keyword)
  const colorAt = (position: number) => {
    let cursor = 0
    for (const span of line.spans) {
      const start = cursor
      cursor += span.text.length
      if (position >= start && position < cursor) return span.fg.toInts()
    }
    return undefined
  }
  const colors = Array.from({ length: keyword.length }, (_, index) => colorAt(offset + index))
  expect(colors.filter((color) => color !== undefined)).toHaveLength(keyword.length)
  expect(new Set(colors.map((color) => color!.join(","))).size).toBeGreaterThanOrEqual(4)

  const status = setup.captureSpans().lines.find((item) =>
    item.spans
      .map((span) => span.text)
      .join("")
      .includes("ultracode · alt+u to ignore"),
  )!
  const label = status.spans.find((span) => span.text === "ultracode")!
  const hint = status.spans.find((span) => span.text === " · alt+u to ignore")!
  expect(label.fg.toInts()).not.toEqual(hint.fg.toInts())

  setup.mockInput.pressKey("u", { meta: true })
  const ignored = await setup.waitForFrame((f) => f.includes("ultracode ignored · alt+u to undo"), {
    maxPasses: 200,
  })
  expect(ignored).toContain("ultracode build this")
  const ignoredLines = ignored.split("\n")
  const ignoredPrompt = ignoredLines.findIndex((line) => line.includes("ultracode build this"))
  expect(inside(ignoredLines[ignoredPrompt + 1])).toMatch(/^\s*─{20,}\s*$/)
  expect(ignoredLines[ignoredPrompt + 2]).toContain("ultracode ignored · alt+u to undo")
}, 15_000)

test("prompt drops the keyword segment at 80 columns and never grows a row", async () => {
  await using state = await tmpdir()
  await using setup = await setupApp(80, state.path)
  await setup.ready
  await setup.waitForFrame((f) => f.includes("opus-4 · Demo │ ctx"), { maxPasses: 400 })

  await setup.mockInput.typeText("ultracode build this")
  const frame = await setup.waitForFrame((f) => f.includes("ultracode build this"), { maxPasses: 200 })
  if (process.env.PROMPT_FRAMES) console.log(`--- ultracode 80 ---\n${lastLines(frame, 6)}`)
  const lines = frame.split("\n")
  const prompt = lines.findIndex((line) => line.includes("ultracode build this"))
  expect(lines[prompt + 1]).toMatch(/^(?:\s*│)?\s*─{20,}\s*$/)
  // At 80 columns the width order gives up the keyword segment before it gives
  // up the data segments; the prompt still never grows a row.
  expect(frame).not.toContain("alt+u to ignore")
  expect(lines[prompt + 2]).toContain("packages/tui main")
}, 15_000)

test("session ultracode keeps its surface in the footer, not the status line", async () => {
  await using state = await tmpdir()
  await using setup = await setupApp(terminalFor(120), state.path, ["build", "plan"], { ultracode: true })
  await setup.ready
  await setup.waitForFrame((f) => f.includes("ultracode on (/effort)"), { maxPasses: 400 })

  await setup.mockInput.typeText("ultracode build this")
  const frame = await setup.waitForFrame((f) => f.includes("ultracode build this"), { maxPasses: 200 })
  expect(frame).toContain("ultracode on (/effort)")
  expect(frame).not.toContain("alt+u to ignore")
}, 15_000)

test("the ultracode keyword paints a rainbow in the prompt frame", async () => {
  await using state = await tmpdir()
  await using setup = await setupApp(80, state.path)
  await setup.ready
  await setup.waitForFrame((f) => /^(?:\s*│)?\s*› /m.test(f), { maxPasses: 400 })

  await setup.mockInput.typeText("ultracode build this")
  await setup.waitForFrame((f) => f.includes("ultracode build this"), { maxPasses: 200 })

  const { keyword, plain } = await promptKeywordColours(setup)
  expect(keyword.filter((colour) => colour !== undefined)).toHaveLength("ultracode".length)
  // The glow paints one hue per character, so the word must not come out one colour.
  expect(new Set(keyword).size).toBeGreaterThan(1)
  // ...and it is not left in the plain prompt-text colour the rest of the row uses.
  expect(plain).toBeDefined()
  expect(keyword).not.toContain(plain)
  // Animations are off here: the rainbow is static and never sweeps.
  await Bun.sleep(600)
  expect((await promptKeywordColours(setup)).keyword).toEqual(keyword)
}, 15_000)

test("the ultracode shimmer advances while the keyword is on screen", async () => {
  await using state = await tmpdir()
  await using setup = await setupApp(80, state.path, ["build", "plan"], {}, true)
  await setup.ready
  await setup.waitForFrame((f) => /^(?:\s*│)?\s*› /m.test(f), { maxPasses: 400 })

  await setup.mockInput.typeText("ultracode build this")
  await setup.waitForFrame((f) => f.includes("ultracode build this"), { maxPasses: 200 })

  const first = (await promptKeywordColours(setup)).keyword
  let swept = first
  // The sweep is off the word between passes, so allow a full cycle for it to
  // travel across and repaint the row.
  for (let attempt = 0; attempt < 60 && swept.join() === first.join(); attempt++) {
    await Bun.sleep(ULTRACODE_GLOW_INTERVAL)
    swept = (await promptKeywordColours(setup)).keyword
  }
  // The highlight travels across the word: the frame repaints with new colours.
  expect(swept.join()).not.toBe(first.join())
  // The rainbow stays underneath the sweep.
  expect(new Set(swept).size).toBeGreaterThan(1)
}, 15_000)
