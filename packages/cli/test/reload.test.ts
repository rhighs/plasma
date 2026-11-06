import { expect, test } from "bun:test"
import { Option } from "effect"
import { decodeStateText, decodeStateValue, type TuiReloadState } from "../src/reload-state"

const state = {
  intent: { type: "home", location: { directory: "/work", workspaceID: "wrk_test" } },
  startup: { routeConsumed: false, promptConsumed: true, promptID: "msg_prompt" },
} satisfies TuiReloadState

test("reload state round trips through the state file text", () => {
  expect(Option.getOrUndefined(decodeStateText(JSON.stringify(state)))).toEqual(state)
})

test("reload state decodes a session intent", () => {
  const session = {
    intent: { type: "session", sessionID: "ses_reload" },
    startup: { routeConsumed: true, promptConsumed: true },
  } satisfies TuiReloadState
  expect(Option.getOrUndefined(decodeStateValue(session))).toEqual(session)
})

test("an unknown intent or a malformed state file is rejected", () => {
  expect(Option.isNone(decodeStateText(JSON.stringify({ intent: { type: "settings" }, startup: state.startup })))).toBe(
    true,
  )
  expect(Option.isNone(decodeStateText("{"))).toBe(true)
  expect(Option.isNone(decodeStateValue(undefined))).toBe(true)
})
