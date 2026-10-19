import type { ChannelPost } from "@supercode/client"
import { describe, expect, it } from "vitest"
import {
  classify,
  deliver,
  discard,
  enqueue,
  loadIntents,
  reconcile,
  resend,
  saveIntents,
  settle,
  type OutboxApi,
  type OutboxStore,
} from "./conversationOutbox"

const memory = (initial: string | null = null): OutboxStore & { raw: () => string | null } => {
  let raw = initial
  return { read: () => raw, write: (val) => (raw = val), raw: () => raw }
}

const stored = (
  id: string,
  text: string,
  input: { sessionID: string; channelID: string; replyTo?: string },
): ChannelPost => ({
  id,
  channelID: input.channelID,
  seq: 1,
  from: "user",
  text,
  mentions: [],
  time: { created: 1 },
})

const declared = (tag: string, message: string) => Object.assign(new Error(message), { _tag: tag })

describe("outcome classification", () => {
  it("treats declared server errors as refused and everything else as unknown", () => {
    expect(classify(declared("InvalidRequestError", "archived"))).toEqual({ kind: "refused", error: "archived" })
    expect(classify(new Error("Transport: fetch failed"))).toEqual({ kind: "unknown" })
    expect(classify("boom")).toEqual({ kind: "unknown" })
  })
})

describe("deliver", () => {
  it("sends the stable post id and reports a known outcome", async () => {
    const sent: unknown[] = []
    const api: OutboxApi = {
      post: async (input) => (sent.push(input), stored(input.id, input.text, input)),
      posts: async () => [],
    }
    const { intent } = enqueue([], { sessionID: "ses_1", channelID: "chn_1", text: "hi", replyTo: "chp_0" })
    const out = await deliver(api, intent)
    expect(out.kind).toBe("known")
    expect(sent).toEqual([{ sessionID: "ses_1", channelID: "chn_1", id: intent.id, text: "hi", replyTo: "chp_0" }])
  })

  it("keeps the same id across an unknown outcome and a retry so the server can dedupe", async () => {
    const seen: string[] = []
    let calls = 0
    const api: OutboxApi = {
      post: async (input) => {
        seen.push(input.id)
        if (++calls === 1) throw new Error("Transport: connection reset")
        return stored(input.id, input.text, input)
      },
      posts: async () => [],
    }
    const first = enqueue([], { sessionID: "ses_1", channelID: "chn_1", text: "hi" })
    const out1 = await deliver(api, first.intent)
    expect(out1).toEqual({ kind: "unknown" })
    const waiting = settle(first.intents, first.intent.id, out1)
    expect(waiting[0]?.state).toBe("unknown")
    const again = resend(waiting, first.intent.id)
    expect(again[0]?.state).toBe("sending")
    const out2 = await deliver(api, again[0]!)
    expect(out2.kind).toBe("known")
    expect(settle(again, first.intent.id, out2)).toEqual([])
    expect(new Set(seen).size).toBe(1)
  })

  it("keeps a refused post visible with its reason and never offers a blind resend", async () => {
    const api: OutboxApi = {
      post: async () => {
        throw declared("InvalidRequestError", "#plans is archived.")
      },
      posts: async () => [],
    }
    const { intents, intent } = enqueue([], { sessionID: "ses_1", channelID: "chn_1", text: "hi" })
    const out = await deliver(api, intent)
    const next = settle(intents, intent.id, out)
    expect(next[0]).toMatchObject({ state: "refused", error: "#plans is archived." })
    expect(resend(next, intent.id)[0]?.state).toBe("refused")
    expect(discard(next, intent.id)).toEqual([])
  })
})

describe("persistence", () => {
  it("restores an interrupted send as unknown and keeps refused ones", () => {
    const store = memory()
    const a = enqueue([], { sessionID: "ses_1", channelID: "chn_1", text: "a" })
    const b = enqueue(a.intents, { sessionID: "ses_1", channelID: "chn_1", text: "b" })
    saveIntents(store, settle(b.intents, b.intent.id, { kind: "refused", error: "no" }))
    const loaded = loadIntents(store)
    expect(loaded.map((i) => [i.text, i.state])).toEqual([
      ["a", "unknown"],
      ["b", "refused"],
    ])
    expect(loaded[0]?.id).toBe(a.intent.id)
  })

  it("ignores corrupt or foreign storage", () => {
    expect(loadIntents(memory("{not json"))).toEqual([])
    expect(loadIntents(memory('{"a":1}'))).toEqual([])
    expect(loadIntents(memory('[{"id":1},{"id":"chp_1","sessionID":"s","channelID":"c","text":"t"}]'))).toHaveLength(1)
  })
})

describe("reconcile", () => {
  it("resolves an unknown intent from a readback of the channel", async () => {
    const { intent } = enqueue([], { sessionID: "ses_1", channelID: "chn_1", text: "hi" })
    const delivered: OutboxApi = {
      post: async () => stored("x", "", intent),
      posts: async () => [stored(intent.id, "hi", intent)],
    }
    expect((await reconcile(delivered, intent)).kind).toBe("known")
    const missing: OutboxApi = { post: delivered.post, posts: async () => [] }
    expect(await reconcile(missing, intent)).toEqual({ kind: "unknown" })
    const down: OutboxApi = {
      post: delivered.post,
      posts: async () => {
        throw new Error("Transport")
      },
    }
    expect(await reconcile(down, intent)).toEqual({ kind: "unknown" })
  })
})
