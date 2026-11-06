import { describe, expect, test } from "bun:test"
import { diffPath, inboxPath, notificationPath, sessionPath } from "../src/paths.js"

/**
 * The URL vocabulary is the only thing the two clients have to agree on: a
 * link, a notification tap and a browser refresh must all land on the same
 * screen. These are the shapes the routes are built from.
 */
describe("the shared URL vocabulary", () => {
  test("a session URL is machine-scoped and encoded", () => {
    expect(sessionPath("mch_1", "pl_2")).toBe("/machine/mch_1/session/pl_2")
    expect(diffPath("mch_1", "pl_2")).toBe("/machine/mch_1/session/pl_2/diff")
    expect(sessionPath("mch/1", "sc 2")).toBe("/machine/mch%2F1/session/sc%202")
  })

  test("the inbox carries the filter as query parameters", () => {
    expect(inboxPath()).toBe("/inbox")
    expect(inboxPath({ machineID: "mch_1" })).toBe("/inbox?machine=mch_1")
    expect(inboxPath({ machineID: "mch_1", sessionID: "pl_2" })).toBe("/inbox?machine=mch_1&session=pl_2")
  })

  test("a notification tap lands on the session, never on Home", () => {
    expect(notificationPath({ machine_id: "mch_1", session_id: "pl_2", kind: "approval" })).toBe(
      "/inbox?machine=mch_1&session=pl_2",
    )
    expect(notificationPath({ machine_id: "mch_1", session_id: "pl_2", kind: "finished" })).toBe(
      "/machine/mch_1/session/pl_2",
    )
    expect(notificationPath({ machine_id: "mch_1", session_id: "pl_2", kind: "failed" })).toBe(
      "/machine/mch_1/session/pl_2",
    )
  })
})
