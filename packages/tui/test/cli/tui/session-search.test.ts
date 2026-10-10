import { expect, test } from "bun:test"
import type { SessionMessageInfo } from "@supercode/client"
import { createSearchIndex, searchEntries, searchKey, searchSnippet } from "../../../src/routes/session/search"

const assistant = (
  id: string,
  created: number,
  content: Extract<SessionMessageInfo, { type: "assistant" }>["content"],
  running = false,
): SessionMessageInfo => ({
  id,
  type: "assistant",
  agent: "build",
  model: { providerID: "fixture", id: "fixture" },
  time: running ? { created } : { created, completed: created + 1 },
  content,
})

test("indexes prompts, replies, reasoning and tool output with the transcript's part identities", () => {
  const entries = [
    { id: "msg_1", type: "user", text: "Fix the Retry logic", time: { created: 1 } } satisfies SessionMessageInfo,
    assistant("msg_2", 2, [
      { type: "text", text: "  " },
      { type: "reasoning", text: "thinking about retry" },
      { type: "text", text: "The retry loop never backs off." },
      {
        type: "tool",
        id: "call_grep",
        name: "grep",
        time: { created: 2, completed: 3 },
        state: {
          status: "completed",
          input: { pattern: "backoff", limit: 5 },
          content: [{ type: "text", text: `src/retry.ts: backoff\n${"x".repeat(5_000)}tail-marker` }],
        },
      },
    ]),
  ].flatMap(searchEntries)

  expect(entries.map((entry) => [entry.messageID, entry.partID, entry.source, entry.label])).toEqual([
    ["msg_1", "message", "prompt", "You"],
    ["msg_2", "reasoning:0", "reasoning", "Reasoning"],
    ["msg_2", "text:1", "reply", "Assistant"],
    ["msg_2", "call_grep", "tool", "grep"],
  ])
  // A hidden thought stays searchable: the hit carries the group's part identity.
  expect(entries[1].text).toBe("thinking about retry")
  const tool = entries[3]
  expect(tool.text.startsWith("backoff\nsrc/retry.ts: backoff")).toBe(true)
  expect(tool.text.length).toBe(2_000)
  expect(tool.text).not.toContain("tail-marker")
})

test("skips encrypted reasoning placeholders that render nothing", () => {
  // The ordinal still advances, so the next visible thought keeps the transcript's part identity.
  expect(
    searchEntries(
      assistant("msg_1", 1, [
        { type: "reasoning", text: "[REDACTED]" },
        { type: "reasoning", text: "Visible thought" },
      ]),
    ),
  ).toMatchObject([{ partID: "reasoning:1", text: "Visible thought" }])
})

test("lists case-insensitive matches newest first and narrows a refined query", () => {
  const index = createSearchIndex()
  index.add([
    { id: "msg_1", type: "user", text: "Add retry to the client", time: { created: 1 } },
    assistant("msg_2", 2, [{ type: "text", text: "Retrying requests now" }]),
    { id: "msg_3", type: "user", text: "Unrelated prompt", time: { created: 3 } },
    assistant("msg_4", 4, [{ type: "text", text: "Done: RETRY with backoff" }]),
  ])

  expect(index.search("retry").map((hit) => hit.entry.messageID)).toEqual(["msg_4", "msg_2", "msg_1"])
  expect(index.search("retry with").map((hit) => hit.entry.messageID)).toEqual(["msg_4"])
  expect(index.search("   ")).toEqual([])

  index.add([{ id: "msg_5", type: "user", text: "retry with jitter", time: { created: 5 } }])
  expect(index.search("retry with").map((hit) => hit.entry.messageID)).toEqual(["msg_5", "msg_4"])
})

test("extracts settled messages once and re-reads a reply until it completes", () => {
  const index = createSearchIndex()
  index.add([
    { id: "msg_1", type: "user", text: "first draft", time: { created: 1 } },
    assistant("msg_2", 2, [{ type: "text", text: "streaming partial" }], true),
  ])
  // A settled message is never extracted again, so later reads of it cost nothing per query.
  index.add([
    { id: "msg_1", type: "user", text: "changed text", time: { created: 1 } },
    assistant("msg_2", 2, [{ type: "text", text: "streaming partial and final words" }]),
  ])
  index.add([assistant("msg_2", 2, [{ type: "text", text: "rewritten after completion" }])])

  expect(index.search("first draft")).toHaveLength(1)
  expect(index.search("changed")).toEqual([])
  expect(index.search("final words").map((hit) => hit.entry.messageID)).toEqual(["msg_2"])
  expect(index.search("rewritten")).toEqual([])
  expect(index.size).toBe(2)
})

test("snippets collapse whitespace around the match", () => {
  const [hit] = (() => {
    const index = createSearchIndex()
    index.add([
      {
        id: "msg_1",
        type: "user",
        text: `${"lead ".repeat(10)}\n\nthe  Needle\tsits here\nafter`,
        time: { created: 1 },
      },
    ])
    return index.search("needle")
  })()

  expect(searchKey(hit.entry)).toBe("msg_1/message")
  expect(searchSnippet(hit, "needle".length)).toEqual({
    before: "…d lead lead lead the ",
    match: "Needle",
    after: " sits here after",
  })
})
