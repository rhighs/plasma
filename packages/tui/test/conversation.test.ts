import { expect, test } from "bun:test"
import type { MailboxInfo } from "@supercode/client"
import { clock, display, hue, pairs, segments, thread, typingMembers } from "../src/util/conversation"

const message = (id: string, from: string, to: string, created: number): MailboxInfo => ({
  id,
  from,
  to,
  kind: "message",
  text: id,
  time: { created },
})

test("display names map senders that are not sessions", () => {
  const names = { ses_a: "alice" }
  expect(display("user", names)).toBe("you")
  expect(display("workflow:wfr_1", names)).toBe("workflow")
  expect(display("task:tsk_1", names)).toBe("task")
  expect(display("ses_a", names)).toBe("alice")
  expect(display("ses_unknown123", names)).toBe("own123")
})

test("pairs groups both directions of a conversation, newest first", () => {
  const list = pairs([
    message("m1", "ses_a", "ses_b", 1),
    message("m2", "ses_b", "ses_a", 2),
    message("m3", "user", "ses_a", 5),
  ])
  expect(list.map((item) => [item.a, item.b, item.count])).toEqual([
    ["user", "ses_a", 1],
    ["ses_a", "ses_b", 2],
  ])
})

test("thread keeps time order and quotes a parent that is not directly above", () => {
  const lines = thread([
    { id: "p1", from: "a", text: "plan?", time: 1 },
    { id: "p3", from: "c", text: "yes", time: 3, replyTo: "p1" },
    { id: "p2", from: "b", text: "unrelated", time: 2 },
    { id: "p4", from: "a", text: "ok", time: 4, replyTo: "p3" },
    { id: "p5", from: "a", text: "orphan", time: 5, replyTo: "gone" },
    { id: "p6", from: "b", text: "late answer to the very first question", time: 6, replyTo: "p1" },
  ])
  expect(lines.map((line) => [line.id, line.reply, line.parent?.id])).toEqual([
    ["p1", false, undefined],
    ["p2", false, undefined],
    ["p3", true, "p1"],
    ["p4", true, undefined],
    ["p5", false, undefined],
    ["p6", true, "p1"],
  ])
})

test("clock shows the date only for days other than today", () => {
  const now = new Date(2026, 9, 1, 15, 0).getTime()
  expect(clock(new Date(2026, 9, 1, 9, 5).getTime(), now)).toBe("09:05")
  expect(clock(new Date(2026, 8, 30, 23, 59).getTime(), now)).toBe("09-30 23:59")
})

test("segments marks only mentions that resolve", () => {
  const names = { ses_a: "alice" }
  expect(segments("@alice: ship it @nobody, ping @lead.", names)).toEqual([
    { text: "@alice:", mention: "alice" },
    { text: " ship it " },
    { text: "@nobody" },
    { text: ", ping " },
    { text: "@lead.", mention: "lead" },
  ])
  expect(segments("hey @ses_a", names)).toEqual([{ text: "hey " }, { text: "@ses_a", mention: "alice" }])
})

test("hue is stable and in range", () => {
  expect(hue("alice", 8)).toBe(hue("alice", 8))
  expect(hue("alice", 8)).toBeLessThan(8)
  expect(hue("x", 0)).toBe(0)
})

test("typingMembers names only members with a turn in flight", () => {
  const names = { ses_a: "alice", ses_b: "bob" }
  const status = (id: string) => (id === "ses_a" ? ("running" as const) : ("idle" as const))
  expect(typingMembers(["ses_a", "ses_b"], names, status)).toEqual(["alice"])
  expect(typingMembers(["ses_a", "ses_b"], names, status, "ses_a")).toEqual([])
  expect(typingMembers([], names, () => "running")).toEqual([])
  expect(typingMembers(["ses_abc123"], {}, () => "running")).toEqual(["abc123"])
})
