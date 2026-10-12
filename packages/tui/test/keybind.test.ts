import { expect, test } from "bun:test"
import path from "node:path"
import { TuiKeybind } from "../src/config/keybind"

const SRC = path.join(import.meta.dir, "../src")

/** Every source file except the keybind tables, which are the thing under test. */
const sources = await Promise.all(
  [...new Bun.Glob("**/*.{ts,tsx}").scanSync({ cwd: SRC })]
    .filter((file) => file !== "config/keybind.ts" && file !== "config/v1/keybind.ts")
    .map((file) => Bun.file(path.join(SRC, file)).text()),
)
const source = sources.join("\n")

const dynamicFamilies = ["session.quick_switch.", "session.tab.select."]

test("leaves shift+tab and agent cycling unbound", () => {
  expect(Object.values(TuiKeybind.Definitions).map((item) => item.default)).not.toContain("shift+tab")
  expect(TuiKeybind.Definitions).not.toHaveProperty("permission.mode.toggle")
  expect(TuiKeybind.Definitions["agent.cycle"].default).toBe("none")
  expect(TuiKeybind.Definitions["agent.cycle.reverse"].default).toBe("none")
})

test("review owns leader d and conversations has its own binding", () => {
  const review = TuiKeybind.Definitions["review.open"].default
  const conversations = TuiKeybind.Definitions["conversations.open"].default
  expect(review).toBe("<leader>d")
  expect(conversations).not.toBe(review)
  expect(conversations).not.toBe("<leader>d")
})

test("exit and queued prompts own distinct chords", () => {
  expect(TuiKeybind.Definitions["app.exit"].default).toBe("ctrl+d,<leader>q")
  expect(TuiKeybind.Definitions["session.queued_prompts"].default).toBe("<leader>shift+p")
  expect(TuiKeybind.Definitions["session.toggle.thinking"].default).toBe("<leader>shift+t")
})

test("tombstones the which-key ids for configuration compatibility", () => {
  const ids = Object.keys(TuiKeybind.Definitions).filter((id) => id.startsWith("which-key."))
  expect(ids).toHaveLength(11)
  for (const id of ids) {
    expect(TuiKeybind.Definitions[id as keyof typeof TuiKeybind.Definitions].default).toBe("none")
    expect(TuiKeybind.Definitions[id as keyof typeof TuiKeybind.Definitions].description).toBe(
      "Deprecated: no panel in this build",
    )
    expect(TuiKeybind.Reserved.has(id)).toBe(true)
  }
})

test("keeps the retired sidebar toggle parseable", () => {
  // A saved cli.json may still bind it; the id has to keep decoding, and nothing may register it.
  const definition = TuiKeybind.Definitions["session.sidebar.toggle"]
  expect(definition.default).toBe("none")
  expect(definition.description).toBe("Deprecated: no sidebar in this build")
  expect(TuiKeybind.Reserved.has("session.sidebar.toggle")).toBe(true)
  expect(TuiKeybind.parse({ "session.sidebar.toggle": "<leader>b" })).toMatchObject({
    "session.sidebar.toggle": "<leader>b",
  })
})

test("every bound definition names a command outside the keybind tables", () => {
  const missing = Object.entries(TuiKeybind.Definitions)
    .filter(([name, item]) => item.default !== "none" && item.default !== false && !TuiKeybind.Reserved.has(name))
    .map(([name]) => name)
    .filter((name) => {
      const family = dynamicFamilies.find((prefix) => name.startsWith(prefix))
      return !source.includes(family ?? `"${name}"`)
    })
  expect(missing).toEqual([])
})
