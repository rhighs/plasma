import type { ChannelPost, MailboxInfo } from "@supercode/client"
import { describe, expect, it } from "vitest"
import { display, fromMessage, fromPost, mergePosts, pairs, segments, thread, unseenAfter } from "./conversations"

const post = (seq: number, extra: Partial<ChannelPost> = {}): ChannelPost => ({
  id: `chp_${seq}`,
  channelID: "chn_1",
  seq,
  from: "user",
  text: `post ${seq}`,
  mentions: [],
  time: { created: 1000 + seq },
  ...extra,
})

const msg = (id: string, from: string, to: string, created: number): MailboxInfo => ({
  id,
  from,
  to,
  kind: "message",
  text: id,
  time: { created },
})

describe("mergePosts", () => {
  it("dedupes repeated events and orders out-of-order arrivals by seq", () => {
    const merged = mergePosts([post(1), post(3)], [post(2), post(3), post(2)])
    expect(merged.map((p) => p.seq)).toEqual([1, 2, 3])
  })

  it("lets a later copy of a post replace the earlier one", () => {
    expect(mergePosts([post(1)], [post(1, { text: "edited" })])[0]?.text).toBe("edited")
  })
})

describe("thread", () => {
  it("orders by seq and quotes a reply parent unless it is directly above", () => {
    const lines = thread([
      fromPost(post(3, { replyTo: "chp_1" })),
      fromPost(post(1)),
      fromPost(post(2)),
      fromPost(post(4, { replyTo: "chp_3" })),
    ])
    expect(lines.map((l) => l.id)).toEqual(["chp_1", "chp_2", "chp_3", "chp_4"])
    expect(lines[2]).toMatchObject({ reply: true, parent: { id: "chp_1" } })
    expect(lines[3]).toMatchObject({ reply: true })
    expect(lines[3]?.parent).toBeUndefined()
  })
})

describe("pairs", () => {
  it("groups nested agent messages by unordered pair, newest activity first", () => {
    const list = pairs([msg("a", "ses_a", "ses_b", 1), msg("b", "ses_b", "ses_a", 2), msg("c", "ses_b", "ses_c", 5)])
    expect(list.map((p) => [p.a, p.b, p.count])).toEqual([
      ["ses_b", "ses_c", 1],
      ["ses_a", "ses_b", 2],
    ])
  })

  it("tags request and result messages", () => {
    expect(fromMessage({ ...msg("r", "a", "b", 1), kind: "request" }).tag).toBe("request")
    expect(fromMessage(msg("m", "a", "b", 1)).tag).toBeUndefined()
  })
})

describe("display and mentions", () => {
  it("names the user, workflow and unknown sessions", () => {
    expect(display("user", {})).toBe("you")
    expect(display("workflow:run", {})).toBe("workflow")
    expect(display("ses_abcdef123", {})).toBe("def123")
    expect(display("ses_a", { ses_a: "lexer" })).toBe("lexer")
  })

  it("marks only known mentions and leaves markup as plain text", () => {
    const parts = segments("@lexer see </post><script>x</script> @nobody", { ses_a: "lexer" })
    expect(parts.filter((p) => p.mention).map((p) => p.mention)).toEqual(["lexer"])
    expect(parts.map((p) => p.text).join("")).toBe("@lexer see </post><script>x</script> @nobody")
  })
})

describe("unseenAfter", () => {
  it("counts new lines only while scrolled away from the bottom", () => {
    expect(unseenAfter(undefined, 5, false, 0)).toBe(0)
    expect(unseenAfter(5, 8, false, 1)).toBe(4)
    expect(unseenAfter(5, 8, true, 4)).toBe(0)
    expect(unseenAfter(8, 8, false, 4)).toBe(4)
  })
})
