import { describe, expect, test } from "bun:test"
import { routeFor } from "../src/notifications/routing.js"

/**
 * The payload is the whole privacy story: `{machine_id, session_id, kind}` and
 * nothing else. This test is what keeps a prompt, a path or a title out of it —
 * and keeps a tap from landing on the app's Home screen.
 */
describe("notification routing", () => {
  test("an approval opens the inbox filtered to its machine and session", () => {
    expect(routeFor({ machine_id: "mch_1", session_id: "sc_2", kind: "approval" })).toBe(
      "/inbox?machine=mch_1&session=sc_2",
    )
  })

  test("finished and failed work opens the session itself", () => {
    expect(routeFor({ machine_id: "mch_1", session_id: "sc_2", kind: "finished" })).toBe("/machine/mch_1/session/sc_2")
    expect(routeFor({ machine_id: "mch_1", session_id: "sc_2", kind: "failed" })).toBe("/machine/mch_1/session/sc_2")
  })

  test("a payload that is not the agreed shape is not navigated on", () => {
    expect(routeFor(undefined)).toBeUndefined()
    expect(routeFor("machine/mch_1/session/sc_2")).toBeUndefined()
    expect(routeFor({ machine_id: "mch_1", session_id: "sc_2" })).toBeUndefined()
    expect(routeFor({ machine_id: "mch_1", session_id: "sc_2", kind: "message" })).toBeUndefined()
    expect(routeFor({ machine_id: "mch_1", kind: "approval" })).toBeUndefined()
  })

  test("extra fields are ignored, so a richer payload still routes correctly", () => {
    expect(routeFor({ machine_id: "mch_1", session_id: "sc_2", kind: "approval", title: "ignored" })).toBe(
      "/inbox?machine=mch_1&session=sc_2",
    )
  })
})
