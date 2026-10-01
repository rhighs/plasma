import { expect, test } from "bun:test"
import { promptHints, promptHintsText } from "../../src/component/prompt/hints"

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
