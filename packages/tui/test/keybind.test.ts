import { expect, test } from "bun:test"
import { TuiKeybind } from "../src/config/keybind"

test("binds shift+tab to the ask/auto toggle and leaves agent cycling unbound", () => {
  expect(TuiKeybind.Definitions["permission.mode.toggle"].default).toBe("shift+tab")
  expect(TuiKeybind.Definitions["agent.cycle"].default).toBe("none")
  expect(TuiKeybind.Definitions["agent.cycle.reverse"].default).toBe("none")
})
