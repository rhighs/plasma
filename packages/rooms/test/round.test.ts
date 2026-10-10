import { describe, expect, test } from "bun:test"
import type { Channel } from "@supercode/schema/channel"
import { Session } from "@supercode/schema/session"
import { roundTargets } from "../src/round"

const member = (id: string, notify: Channel.Notify = "mentions") => ({ sessionID: Session.ID.make(id), notify })

describe("roundTargets", () => {
  test("the user's post wakes every member", () => {
    const targets = roundTargets({
      members: [member("ses_a"), member("ses_b"), member("ses_c")],
      history: [],
      from: "user",
      max: 12,
    })
    expect(targets).toEqual([Session.ID.make("ses_a"), Session.ID.make("ses_b"), Session.ID.make("ses_c")])
  })

  test("an agent's post wakes only the members quiet since the user last spoke", () => {
    const targets = roundTargets({
      members: [member("ses_a"), member("ses_b"), member("ses_c")],
      history: [
        { seq: 1, from: "user" },
        { seq: 2, from: "ses_a" },
        { seq: 3, from: "ses_b" },
      ],
      from: "ses_a",
      max: 12,
    })
    expect(targets).toEqual([Session.ID.make("ses_c")])
  })

  test("the round rests once every voice has spoken", () => {
    const targets = roundTargets({
      members: [member("ses_a"), member("ses_b")],
      history: [
        { seq: 1, from: "user" },
        { seq: 2, from: "ses_a" },
        { seq: 3, from: "ses_b" },
      ],
      from: "ses_a",
      max: 12,
    })
    expect(targets).toEqual([])
  })

  test("never wakes the sender, muted members, or more than the cap", () => {
    const targets = roundTargets({
      members: [member("ses_sender"), member("ses_muted", "none"), member("ses_a"), member("ses_b"), member("ses_c")],
      history: [{ seq: 1, from: "user" }],
      from: "ses_sender",
      max: 2,
    })
    expect(targets).toEqual([Session.ID.make("ses_a"), Session.ID.make("ses_b")])
  })

  test("a user post starts a new round after the room rested", () => {
    const targets = roundTargets({
      members: [member("ses_a"), member("ses_b")],
      history: [
        { seq: 1, from: "user" },
        { seq: 2, from: "ses_a" },
        { seq: 3, from: "ses_b" },
      ],
      from: "user",
      max: 12,
    })
    expect(targets).toEqual([Session.ID.make("ses_a"), Session.ID.make("ses_b")])
  })
})
