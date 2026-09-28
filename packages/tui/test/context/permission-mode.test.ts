import { expect, test } from "bun:test"
import type { ConfigEntry } from "@supercode/client"
import {
  configuredMode,
  newSessionMode,
  sessionMode,
  setConfiguredMode,
  setNewSessionMode,
  toggle,
} from "../../src/context/permission-mode"

const doc = (info: object) => ({ type: "document", info }) as unknown as ConfigEntry

test("the highest-priority config document sets the default mode", () => {
  expect(configuredMode([])).toBe("ask")
  expect(configuredMode([doc({ permission_mode: "auto" })])).toBe("auto")
  expect(configuredMode([doc({ permission_mode: "auto" }), doc({ permission_mode: "ask" })])).toBe("ask")
  expect(configuredMode([doc({ permission_mode: "auto" }), doc({})])).toBe("auto")
})

test("session metadata wins over the configured default; the home toggle only affects new sessions", () => {
  setConfiguredMode("ask")
  expect(sessionMode(undefined)).toBe("ask")
  expect(sessionMode({ permission_mode: "auto" })).toBe("auto")
  expect(sessionMode({ permission_mode: "bogus" })).toBe("ask")
  setNewSessionMode(toggle(newSessionMode()))
  expect(newSessionMode()).toBe("auto")
  expect(sessionMode(undefined)).toBe("ask")
  setNewSessionMode(undefined)
})
