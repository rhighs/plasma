import { expect, test } from "bun:test"
import { helpKeys, helpSections, type HelpCommand } from "../../src/ui/dialog-help"
import type { ShortcutLookup } from "../../src/util/shortcuts"

const lookup = (leader: Record<string, readonly string[]>): ShortcutLookup => ({
  get: () => undefined,
  has: () => false,
  reachable: () => false,
  leader: (id) => leader[id] ?? [],
})

const commands: HelpCommand[] = [
  { id: "terminal.toggle", title: "Toggle terminal pane", group: "Session" },
  { id: "session.timeline", title: "Show session timeline", group: "Session" },
  { id: "model.list", title: "List available models", group: "Model" },
  { id: "prompt.editor", title: "Open external editor", group: "Prompt" },
]

test("lists every leader command with its key and title", () => {
  const keys = helpKeys(
    lookup({
      "terminal.toggle": ["ctrl+x t"],
      "session.timeline": ["ctrl+x g"],
      "model.list": ["ctrl+x m"],
    }),
    commands,
  )
  // Grouped by the command's own group, then by key within the group.
  expect(keys).toEqual([
    { key: "ctrl+x m", title: "List available models", group: "Model" },
    { key: "ctrl+x g", title: "Show session timeline", group: "Session" },
    { key: "ctrl+x t", title: "Toggle terminal pane", group: "Session" },
  ])
})

test("omits commands without a leader binding", () => {
  const keys = helpKeys(lookup({ "terminal.toggle": ["ctrl+x t"] }), commands)
  expect(keys.map((item) => item.title)).toEqual(["Toggle terminal pane"])
})

test("uses only the leader binding when a command has several", () => {
  const keys = helpKeys(lookup({ "model.list": ["ctrl+x m", "ctrl+m"] }), commands)
  expect(keys).toEqual([{ key: "ctrl+x m", title: "List available models", group: "Model" }])
})

test("follows a remapped leader instead of assuming ctrl+x", () => {
  const keys = helpKeys(lookup({ "terminal.toggle": ["space t"] }), commands)
  expect(keys).toEqual([{ key: "space t", title: "Toggle terminal pane", group: "Session" }])
  const sections = helpSections(lookup({ "terminal.toggle": ["space t"] }), commands)
  // The heading follows the rows rather than claiming ctrl+x.
  expect(sections.at(-1)?.title).toBe("space")
})

test("keeps the general shortcut surface and skips the keys section when nothing is bound", () => {
  const general: ShortcutLookup = {
    ...lookup({}),
    get: (id) => (id === "command.palette.show" ? "ctrl+p" : undefined),
    has: (id) => id === "command.palette.show",
  }
  const titles = helpSections(general, commands).map((section) => section.title)
  expect(titles).toContain("shortcuts")
  expect(titles).not.toContain("keys")
})

test("no default binding hardcodes the leader key, so the help filter cannot miss one", async () => {
  const { Definitions, LeaderDefault } = await import("../../src/config/keybind")
  const hardcoded = Object.entries(Definitions)
    .filter(([id, definition]) => id !== "leader" && JSON.stringify(definition.default).includes(LeaderDefault))
    .map(([id]) => id)
  // The keys section matches on the leader *token*, so a literal `ctrl+x` would be invisible there.
  expect(hardcoded).toEqual([])
})
