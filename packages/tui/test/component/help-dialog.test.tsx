/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import { Keymap } from "../../src/context/keymap"
import { LeaderDefault } from "../../src/config/keybind"
import { contentRow, createAppFixture, terminalFor } from "../fixture/app"
import { tmpdir } from "../fixture/fixture"
import { directory, json } from "../fixture/tui-client"

const GLYPH: Record<string, string> = { return: "enter", up: "↑", down: "↓", left: "←", right: "→" }

const session = {
  id: "ses_help",
  title: "Help fixture",
  projectID: "project",
  location: { directory },
  agent: "build",
  model: { providerID: "demo", id: "model" },
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 1, updated: 2 },
}

test("F1 help lists every leader command from the live keymap", async () => {
  await using state = await tmpdir()
  await using setup = await createAppFixture({
    width: terminalFor(100),
    height: 40,
    state: state.path,
    config: { animations: false, tabs: { enabled: false } },
    args: { sessionID: session.id },
    fetch: async (url) => {
      if (url.pathname === "/api/location")
        return json({ directory, project: { id: "project", directory, canonical: directory } })
      if (url.pathname === "/api/agent") return json({ location: { directory }, data: [] })
      if (url.pathname === "/api/provider")
        return json({ location: { directory }, data: [{ id: "demo", name: "Demo" }] })
      if (url.pathname === "/api/model") return json({ location: { directory }, data: [] })
      if (url.pathname === "/api/command") return json({ location: { directory }, data: [] })
      if (url.pathname === "/api/skill") return json({ location: { directory }, data: [] })
      if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
      if (url.pathname === `/api/session/${session.id}/inbox`) return json({ data: [] })
      if (url.pathname === `/api/session/${session.id}/message`) return json({ data: [], cursor: {} })
      if (/^\/api\/session\/[^/]+\/(permission|agent|model)$/.test(url.pathname))
        return new Response(null, { status: 204 })
    },
  })
  await setup.ready
  await setup.waitForFrame((frame) => /^(?:\s*│)?\s*› /m.test(frame))

  // Every leader binding the keymap holds, taken before the dialog opens: the sheet has to name
  // each one, including commands the open modal makes temporarily unreachable.
  const leaderBindings = Keymap.graph({ includeTargets: false }).bindings.filter(
    (binding) => binding.sequence[0]?.tokenName === "leader" && binding.command,
  )
  expect(leaderBindings.length).toBeGreaterThan(20)

  setup.mockInput.pressKey("F1")
  await setup.waitForFrame((frame) => frame.includes("autonomy"))

  const rows = new Set<string>()
  for (let step = 0; step < 90; step++) {
    for (const line of setup.captureCharFrame().split("\n"))
      if (line.includes("ctrl+x")) rows.add(contentRow(line).trim())
    setup.mockInput.pressArrow("down")
    await setup.renderOnce()
  }

  const text = [...rows].join("\n")
  // Spot-check the commands a curated list kept missing, then every leader key the graph holds.
  expect(text).toContain("terminal pane")
  expect(text).toContain("ctrl+x t")
  expect(text).toContain("MCP servers")
  const rendered = [...rows].map((row) => row.trim())
  const missing = leaderBindings.filter((binding) => {
    // The graph names raw strokes and the leader token; the sheet prints the configured leader key
    // and the display glyphs, so map the first stroke and translate the glyph-only names.
    const key = binding.sequence
      .map((part, index) => {
        if (index === 0) return LeaderDefault
        const display = part.display ?? part.tokenName ?? ""
        return GLYPH[display] ?? display
      })
      .join(" ")
    // The key column is padded, so a row matches only when the key ends at a column boundary:
    // "ctrl+x l" must not be satisfied by the "ctrl+x left" row.
    return !rendered.some((row) => row.startsWith(key) && (row.length === key.length || row[key.length] === " "))
  })
  expect(missing.map((binding) => binding.command)).toEqual([])
})
