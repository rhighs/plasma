import { expect, test } from "bun:test"
import path from "node:path"
import { Option } from "effect"
import { decodeStateText, decodeStateValue } from "../src/reload-state"

// The Rust client writes and reads these states (crates/plasma-tui/tests/wiring.rs), so a schema change on
// either side fails against the same file.
const states: Record<string, unknown> = await Bun.file(
  path.join(import.meta.dir, "../../../crates/plasma-tui/testdata/reload-states.json"),
).json()

test("decodes every state the Rust client records and hands it back unchanged", () => {
  expect(Object.keys(states)).toEqual(["session", "home", "launch"])
  Object.values(states).forEach((state) => {
    const decoded = decodeStateText(JSON.stringify(state))
    expect(Option.isSome(decoded)).toBe(true)
    expect(JSON.parse(JSON.stringify(Option.getOrThrow(decoded)))).toEqual(state)
  })
})

test("rejects a state whose intent tag the Rust client does not write", () => {
  expect(
    Option.isNone(
      decodeStateValue({
        intent: { type: "Session", sessionID: "ses_active" },
        startup: { routeConsumed: true, promptConsumed: true },
      }),
    ),
  ).toBe(true)
})
