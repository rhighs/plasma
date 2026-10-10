import { describe, expect, test } from "bun:test"
import { ROOMS_REF } from "../src/room"
import { roomToOpen } from "../src/room-open"

describe("room navigation", () => {
  const event = { channel: { id: "chn_1", rootID: "ses_root", ruleRef: ROOMS_REF } }

  test("opens a room created for the tree the user is viewing", () => {
    expect(roomToOpen(event, { type: "session", sessionID: "ses_child" }, () => "ses_root")).toEqual({
      sessionID: "ses_root",
      channelID: "chn_1",
    })
  })

  test("ignores ordinary channels, other trees and non-session routes", () => {
    expect(
      roomToOpen(
        { channel: { id: "chn_1", rootID: "ses_root" } },
        { type: "session", sessionID: "ses_a" },
        () => "ses_root",
      ),
    ).toBeUndefined()
    expect(
      roomToOpen(
        { channel: { id: "chn_1", rootID: "ses_root", ruleRef: "some.other.plugin" } },
        { type: "session", sessionID: "ses_a" },
        () => "ses_root",
      ),
    ).toBeUndefined()
    expect(
      roomToOpen(
        { channel: { id: "chn_1", rootID: "ses_other", ruleRef: ROOMS_REF } },
        { type: "session", sessionID: "ses_a" },
        () => "ses_root",
      ),
    ).toBeUndefined()
    expect(roomToOpen(event, { type: "home" }, () => "ses_root")).toBeUndefined()
  })
})
