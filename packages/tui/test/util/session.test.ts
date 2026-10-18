import { describe, expect, test } from "bun:test"
import type { SessionMessageInfo } from "@supercode/client"
import { contextUsage, lastAssistantWithUsage, sessionFamily } from "../../src/util/session"
import { model } from "../fixture/local"

const assistant = (id: string, input: number): SessionMessageInfo => ({
  id,
  type: "assistant",
  agent: "build",
  model: { id: "model", providerID: "provider" },
  content: [],
  tokens: { input, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 0 },
})

describe("util.session", () => {
  test("flattens nested subagents from any session in the family", () => {
    const sessions = [
      { id: "root" },
      { id: "child-a", parentID: "root" },
      { id: "grandchild-a", parentID: "child-a" },
      { id: "great-grandchild-a", parentID: "grandchild-a" },
      { id: "grandchild-a2", parentID: "child-a" },
      { id: "child-b", parentID: "root" },
      { id: "grandchild-b", parentID: "child-b" },
    ]

    expect(sessionFamily(sessions, "great-grandchild-a")).toEqual([
      { session: sessions[1], prefix: "" },
      { session: sessions[2], prefix: "├─ " },
      { session: sessions[3], prefix: "│  └─ " },
      { session: sessions[4], prefix: "└─ " },
      { session: sessions[5], prefix: "" },
      { session: sessions[6], prefix: "└─ " },
    ])
  })

  test("tracks usage across undo and redo boundaries", () => {
    const messages = [assistant("msg_z", 10), assistant("msg_a", 30)]

    expect(lastAssistantWithUsage(messages)?.tokens.input).toBe(30)
    expect(lastAssistantWithUsage(messages, "msg_a")?.tokens.input).toBe(10)
    expect(lastAssistantWithUsage(messages, "msg_missing")).toBeUndefined()
    expect(lastAssistantWithUsage(messages)?.tokens.input).toBe(30)
  })

  test("resets usage at completed compaction until the next assistant reports it", () => {
    const compaction: SessionMessageInfo = {
      id: "msg_compaction",
      type: "compaction",
      status: "completed",
      reason: "manual",
      summary: "Current state",
      recent: "",
      time: { created: 0 },
    }
    const messages = [assistant("msg_before", 30), compaction]

    expect(lastAssistantWithUsage(messages)).toBeUndefined()

    messages.push(assistant("msg_after", 5))
    expect(lastAssistantWithUsage(messages)?.tokens.input).toBe(5)
  })

  test("measures context usage against the input window of split-window models", () => {
    const messages = [assistant("msg_a", 272_000)]
    const split = { ...model("model"), limit: { context: 400_000, input: 272_000, output: 128_000 } }
    const unified = { ...model("model"), limit: { context: 400_000, output: 128_000 } }

    expect(contextUsage(messages, [split])).toEqual({
      tokens: 272_000,
      window: 272_000,
      percent: 100,
      series: [272_000],
    })
    expect(contextUsage(messages, [unified])).toEqual({
      tokens: 272_000,
      window: 400_000,
      percent: 68,
      series: [272_000],
    })
    expect(contextUsage(messages, [])).toEqual({
      tokens: 272_000,
      window: undefined,
      percent: undefined,
      series: [272_000],
    })
  })

  test("tracks one series point per step and skips zero measurements", () => {
    const messages = [assistant("msg_a", 10), assistant("msg_b", 0), assistant("msg_c", 30)]

    expect(contextUsage(messages, [])?.series).toEqual([10, 30])
    expect(contextUsage(messages, [], "msg_c")?.series).toEqual([10])
    expect(contextUsage(messages, [], "msg_missing")).toBeUndefined()
  })

  test("drops the series at a completed compaction and keeps it across undo boundaries", () => {
    const compaction: SessionMessageInfo = {
      id: "msg_compaction",
      type: "compaction",
      status: "completed",
      reason: "manual",
      summary: "Current state",
      recent: "",
      time: { created: 0 },
    }
    const messages = [assistant("msg_before", 30), assistant("msg_mid", 40), compaction, assistant("msg_after", 5)]

    expect(contextUsage(messages, [])?.series).toEqual([5])

    const linear = [assistant("msg_a", 30), assistant("msg_b", 40), assistant("msg_c", 5)]
    expect(contextUsage(linear, [], "msg_c")?.series).toEqual([30, 40])
  })
})
