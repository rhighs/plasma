import { expect, test } from "bun:test"
import { promptHints, promptHintsText } from "../../src/component/prompt/hints"
import { resolveShortcutSurfaces, type ShortcutLookup, type ShortcutSurface } from "../../src/util/shortcuts"

const hints = [
  { id: "command.palette.show", key: "ctrl+p", label: "commands" },
  { id: "agents.focus", key: "ctrl+x o", label: "agents" },
  { id: "mcp.list", key: "/mcps", label: "mcp servers" },
]

test("keeps the hints that fit and drops the tail", () => {
  const all = promptHintsText(hints)
  expect(promptHints(hints, all.length)).toEqual(hints)
  expect(promptHints(hints, promptHintsText(hints.slice(0, 2)).length).map((hint) => hint.id)).toEqual([
    "command.palette.show",
    "agents.focus",
  ])
  expect(promptHints(hints, 0)).toEqual([])
})

test("state-dependent surfaces hide while their command is unreachable", () => {
  const surfaces: ShortcutSurface[] = [
    { id: "agents.focus", label: "agents", always: true },
    { id: "session.interrupt", label: "interrupt" },
  ]
  const shortcuts: ShortcutLookup = {
    get: (id) => (id === "agents.focus" ? "ctrl+x o" : id === "session.interrupt" ? "ctrl+c" : undefined),
    has: () => true,
    reachable: (id) => id === "agents.focus",
  }
  // The stable discovery hint stays; the interrupt hint disappears when another command owns ctrl+c.
  expect(resolveShortcutSurfaces(surfaces, shortcuts)).toEqual([
    { id: "agents.focus", key: "ctrl+x o", label: "agents" },
  ])
  expect(resolveShortcutSurfaces(surfaces, { ...shortcuts, reachable: () => true })).toEqual([
    { id: "agents.focus", key: "ctrl+x o", label: "agents" },
    { id: "session.interrupt", key: "ctrl+c", label: "interrupt" },
  ])
})
