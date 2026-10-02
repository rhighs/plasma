import { expect, test } from "bun:test"
import { TuiKeybind } from "../src/config/keybind"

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
