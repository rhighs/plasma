import { Link } from "@supercode/remote/link"
import { Outbox } from "@supercode/remote/outbox"
import { RelayExecutor, type LocalCalls } from "@supercode/remote/relay"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
import { Database } from "bun:sqlite"
import { describe, expect, test } from "bun:test"
import { Effect } from "effect"
import { mkdtempSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"

/**
 * The connector's half of replay: resolving a client's anchor against the
 * local server, and handing over what was buffered while the link was down.
 *
 * The local server is the one thing faked — it is another process — while the
 * decisions this connector owns (which read serves a forward window, what an
 * unresolvable anchor means, the order a handover puts frames on the wire) run
 * for real.
 */
const path = (name: string) => join(mkdtempSync(join(tmpdir(), "supercode-remote-gap-")), name)

interface Read {
  readonly sessionID: string
  readonly limit?: number
  readonly order?: string
  readonly cursor?: string
}

const calls = (options: { forward?: unknown; head?: unknown } = {}) => {
  const seen: Read[] = []
  const client = {
    session: {
      list: () => Promise.resolve({ data: [] }),
      get: () => Promise.resolve({}),
      active: () => Promise.resolve({}),
      interrupt: () => Promise.resolve({}),
      prompt: () => Promise.resolve({}),
      diff: () => Promise.resolve({}),
      messages: (input: Read) => {
        seen.push(input)
        if (input.cursor !== undefined)
          return options.forward instanceof Error ? Promise.reject(options.forward) : Promise.resolve(options.forward)
        return Promise.resolve(options.head)
      },
    },
    permission: {
      list: () => Promise.resolve([]),
      reply: () => Promise.resolve(undefined),
    },
    project: { list: () => Promise.resolve([]) },
  }
  return { client, seen }
}

const request = (over: Partial<Record<string, unknown>> = {}): RemoteFrame.Request =>
  ({
    t: "req",
    id: "rq_1",
    method: "session.messages",
    params: { sessionID: "sc_1", anchor: "msg_1", limit: 200 },
    ...over,
  }) as RemoteFrame.Request

const answer = (client: LocalCalls, frame: RemoteFrame.Request) =>
  Effect.runPromise(RelayExecutor.execute(client, frame))

const gone = () => Object.assign(new Error("Session not found: sc_1"), { name: "SessionNotFoundError" })

describe("anchor windows", () => {
  test("the server's own continuation is what carries the anchor to the local read", () => {
    const decoded = JSON.parse(Buffer.from(RelayExecutor.cursorAfter("msg_7"), "base64url").toString("utf8"))
    expect(decoded).toEqual({ id: "msg_7", order: "asc", direction: "next" })
  })

  test("a window is served oldest first, with the last message as the new anchor", async () => {
    const { client, seen } = calls({ forward: { data: [{ id: "msg_2" }, { id: "msg_3" }], cursor: {} } })
    const result = await answer(client, request())

    expect(seen[0]).toMatchObject({ sessionID: "sc_1", limit: 200, cursor: RelayExecutor.cursorAfter("msg_1") })
    expect(result).toEqual({
      t: "res",
      id: "rq_1",
      ok: true,
      data: { messages: [{ id: "msg_2" }, { id: "msg_3" }], anchor: "msg_3" },
    })
  })

  test("an anchor that is the newest message is an empty window, not a hole", async () => {
    const { client } = calls({ forward: { data: [], cursor: {} }, head: { data: [{ id: "msg_1" }] } })
    const result = await answer(client, request())

    expect(result).toEqual({ t: "res", id: "rq_1", ok: true, data: { messages: [], anchor: "msg_1" } })
  })

  test("an anchor the server cannot resolve is reported, never served as an empty window", async () => {
    // The local read answers an unresolvable anchor with an empty page, which
    // is why the head has to be read to tell the two cases apart.
    const { client } = calls({ forward: { data: [], cursor: {} }, head: { data: [{ id: "msg_9" }] } })
    const result = await answer(client, request())

    expect(result).toMatchObject({ ok: false, error: { code: "anchor_unavailable" } })
  })

  test("a session the machine no longer has is its own code", async () => {
    const { client } = calls({ forward: gone() })
    const result = await answer(client, request())

    expect(result).toMatchObject({ ok: false, error: { code: "session_not_found" } })
  })

  test("without an anchor the read is relayed as the caller gave it", async () => {
    const { client, seen } = calls({ head: { data: [{ id: "msg_9" }], cursor: {} } })
    const result = await answer(client, request({ params: { sessionID: "sc_1", order: "desc" } }))

    expect(seen[0]).toEqual({ sessionID: "sc_1", order: "desc" })
    expect(result).toMatchObject({ ok: true })
  })
})

describe("outbox handover", () => {
  const evt = (seq: number): RemoteFrame.Event => ({
    t: "evt",
    session_id: "sc_1",
    event_seq: seq,
    event: { seq },
  })

  test("a drop report goes ahead of the buffered frames and clears once sent", async () => {
    const file = path("outbox.db")
    const seeded = await Effect.runPromise(Outbox.make(file))
    await Effect.runPromise(seeded.append(evt(1)))
    await Effect.runPromise(seeded.append(evt(2)))
    await Effect.runPromise(seeded.close)
    // The first two age out; the next two are still inside the retention window.
    const db = new Database(file)
    db.run("UPDATE outbox SET created_at = created_at - ?", [Outbox.maxAgeMillis + 60_000])
    db.close()
    const before = await Effect.runPromise(Outbox.make(file))
    await Effect.runPromise(before.append(evt(3)))
    await Effect.runPromise(before.append(evt(4)))
    await Effect.runPromise(before.close)

    const outbox = await Effect.runPromise(Outbox.make(file))
    const sent: RemoteFrame.FromMachine[] = []
    await Effect.runPromise(Link.drainOutbox(outbox, (frame) => Effect.sync(() => void sent.push(frame))))

    expect(sent[0]).toEqual({ t: "resync_required", reason: "queue_overflow" })
    expect(sent.slice(1)).toEqual([evt(3), evt(4)])
    // Handed over, so a reconnect is not told about this hole again.
    expect(await Effect.runPromise(outbox.read(10))).toEqual({ resync: false, frames: [] })
    await Effect.runPromise(outbox.close)
  })

  test("an intact buffer is replayed with no marker", async () => {
    const file = path("outbox.db")
    const outbox = await Effect.runPromise(Outbox.make(file))
    await Effect.runPromise(outbox.append(evt(1)))
    await Effect.runPromise(outbox.append(evt(2)))

    const sent: RemoteFrame.FromMachine[] = []
    await Effect.runPromise(Link.drainOutbox(outbox, (frame) => Effect.sync(() => void sent.push(frame))))

    expect(sent).toEqual([evt(1), evt(2)])
    expect(await Effect.runPromise(outbox.read(10))).toEqual({ resync: false, frames: [] })
    await Effect.runPromise(outbox.close)
  })
})
