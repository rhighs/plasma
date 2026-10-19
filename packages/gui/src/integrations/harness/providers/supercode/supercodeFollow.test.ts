import { createServer, type Server, type ServerResponse } from "node:http"
import type { AddressInfo } from "node:net"
import { afterEach, describe, expect, it, vi } from "vitest"
import type { HarnessEvent } from "../../core/types"
import { createSupercodeTransport, type SupercodeFollowState, type SupercodeWatermarks } from "./supercodeTransport"

type Script = (res: ServerResponse) => void

const servers: Server[] = []
afterEach(() => {
  servers.splice(0).forEach((s) => {
    s.closeAllConnections()
    s.close()
  })
})

const durable = (seq: number, delta: string) => ({
  id: `evt_${seq}`,
  created: seq,
  type: "session.text.delta",
  durable: { aggregateID: "ses_1", seq, version: 1 },
  data: { delta },
})
const synced = (seq?: number) => ({ type: "log.synced", aggregateID: "ses_1", ...(seq === undefined ? {} : { seq }) })
const send = (res: ServerResponse, ...items: unknown[]) =>
  items.forEach((i) => res.write(`data: ${JSON.stringify(i)}\n\n`))

async function serve(scripts: Script[]) {
  const afters: (string | null)[] = []
  const server = createServer((req, res) => {
    const url = new URL(req.url ?? "", "http://x")
    afters.push(url.searchParams.get("after"))
    res.writeHead(200, { "content-type": "text/event-stream" })
    scripts[Math.min(afters.length - 1, scripts.length - 1)](res)
  })
  servers.push(server)
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
  return { server, url: `http://127.0.0.1:${(server.address() as AddressInfo).port}`, afters }
}

function run(url: string, retry = { max: 3, delayMs: () => 5 }, watermarks?: SupercodeWatermarks) {
  const transport = createSupercodeTransport({
    resolveEndpoint: async () => ({ url }) as never,
    headers: () => ({}),
    retry,
    ...(watermarks ? { watermarks } : {}),
  })
  const events: HarnessEvent[] = []
  const states: SupercodeFollowState[] = []
  const ctl = new AbortController()
  let settled = 0
  const done = transport
    .follow(
      "ses_1",
      ctl.signal,
      (e) => events.push(e),
      () => settled++,
      undefined,
      (s) => states.push(s),
    )
    .then(
      () => null,
      (err: Error) => err,
    )
  return { events, states, ctl, done, settled: () => settled }
}

const memory = (init: [string, number][] = []): SupercodeWatermarks & { map: Map<string, number> } => {
  const map = new Map(init)
  return { map, get: (id) => map.get(id), set: (id, seq) => void map.set(id, seq) }
}

const texts = (events: HarnessEvent[]) => events.flatMap((e) => (e.type === "message.delta" ? [e.text] : []))

describe("supercode follow replay", () => {
  it("skips history before the sync marker and resumes after the watermark on reconnect", async () => {
    const { url, afters } = await serve([
      (res) => {
        send(res, durable(1, "old"), durable(2, "old2"), synced(2), durable(3, "a"))
        res.end()
      },
      (res) => send(res, durable(4, "b"), synced(4)),
    ])
    const f = run(url)
    await vi.waitFor(() => expect(texts(f.events)).toHaveLength(2))
    f.ctl.abort()
    await f.done
    expect(texts(f.events)).toEqual(["a", "b"])
    expect(afters[0]).toBeNull()
    expect(afters[1]).toBe("3")
    expect(f.states).toContain("reconnecting")
    expect(f.states.at(-1)).toBe("live")
  })

  it("drops duplicate and out-of-order events", async () => {
    const { url } = await serve([
      (res) => send(res, synced(1), durable(2, "x"), durable(2, "x"), durable(1, "late"), durable(3, "y")),
    ])
    const f = run(url)
    await vi.waitFor(() => expect(texts(f.events)).toHaveLength(2))
    f.ctl.abort()
    await f.done
    expect(texts(f.events)).toEqual(["x", "y"])
  })

  it("reports a stale log when a gap persists across resyncs", async () => {
    const { url, afters } = await serve([(res) => send(res, synced(1), durable(2, "x"), durable(5, "gap"))])
    const f = run(url, { max: 2, delayMs: () => 1 })
    const err = await f.done
    expect(err?.message).toContain("gap")
    expect(f.states).toContain("stale")
    expect(texts(f.events)).toEqual(["x"])
    expect(afters.slice(1).every((a) => a === "2")).toBe(true)
  })

  it("accepts the first event after an empty log and signals turn end", async () => {
    const { url } = await serve([
      (res) =>
        send(res, synced(), durable(7, "first"), {
          id: "e",
          created: 1,
          type: "session.execution.succeeded",
          durable: { aggregateID: "ses_1", seq: 8, version: 1 },
          data: {},
        }),
    ])
    const f = run(url)
    await vi.waitFor(() => expect(f.settled()).toBe(1))
    f.ctl.abort()
    await f.done
    expect(texts(f.events)).toEqual(["first"])
  })

  it("starts a second follow at its own sync marker without replaying a prior settle", async () => {
    const succeeded = {
      id: "e",
      created: 1,
      type: "session.execution.succeeded",
      durable: { aggregateID: "ses_1", seq: 3, version: 1 },
      data: {},
    }
    const { url, afters } = await serve([
      (res) => send(res, synced(2), durable(3, "a")),
      (res) => send(res, durable(1, "o"), succeeded, synced(3), durable(4, "b")),
    ])
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url }) as never,
      headers: () => ({}),
    })
    const first = new AbortController()
    const e1: HarnessEvent[] = []
    const d1 = transport.follow("ses_1", first.signal, (e) => e1.push(e))
    await vi.waitFor(() => expect(texts(e1)).toEqual(["a"]))
    first.abort()
    await d1
    const second = new AbortController()
    const e2: HarnessEvent[] = []
    let settled = 0
    const d2 = transport.follow(
      "ses_1",
      second.signal,
      (e) => e2.push(e),
      () => settled++,
    )
    await vi.waitFor(() => expect(texts(e2)).toEqual(["b"]))
    second.abort()
    await d2
    expect(settled).toBe(0)
    expect(afters[1]).toBeNull()
  })

  it("resumes after a persisted watermark across a restart, delivering what ran while detached without a stale settle", async () => {
    const succeeded = {
      id: "e",
      created: 1,
      type: "session.execution.succeeded",
      durable: { aggregateID: "ses_1", seq: 5, version: 1 },
      data: {},
    }
    const wm = memory()
    const first = await serve([(res) => send(res, synced(2), durable(3, "a"))])
    const f1 = run(first.url, undefined, wm)
    await vi.waitFor(() => expect(texts(f1.events)).toEqual(["a"]))
    f1.ctl.abort()
    await f1.done
    expect(wm.map.get("ses_1")).toBe(3)
    const second = await serve([(res) => send(res, durable(4, "while-away"), succeeded, synced(5), durable(6, "live"))])
    const f2 = run(second.url, undefined, wm)
    await vi.waitFor(() => expect(texts(f2.events)).toEqual(["while-away", "live"]))
    f2.ctl.abort()
    await f2.done
    expect(second.afters[0]).toBe("3")
    expect(f2.settled()).toBe(0)
    expect(wm.map.get("ses_1")).toBe(6)
  })

  it("drops replayed events at or below a persisted watermark", async () => {
    const wm = memory([["ses_1", 4]])
    const { url } = await serve([
      (res) => send(res, durable(3, "old"), durable(4, "dup"), durable(5, "new"), synced(5)),
    ])
    const f = run(url, undefined, wm)
    await vi.waitFor(() => expect(texts(f.events)).toEqual(["new"]))
    f.ctl.abort()
    await f.done
  })

  it("resyncs from the sync marker and reports stale when the server log is behind the watermark", async () => {
    const wm = memory([["ses_1", 9]])
    const { url } = await serve([(res) => send(res, synced(2), durable(3, "fresh"))])
    const f = run(url, undefined, wm)
    await vi.waitFor(() => expect(texts(f.events)).toEqual(["fresh"]))
    f.ctl.abort()
    await f.done
    expect(f.states).toContain("stale")
    expect(f.states.at(-1)).toBe("live")
    expect(wm.map.get("ses_1")).toBe(3)
  })

  it("keeps independent watermarks per session", async () => {
    const wm = memory([["other", 7]])
    const { url, afters } = await serve([(res) => send(res, synced(1), durable(2, "x"))])
    const f = run(url, undefined, wm)
    await vi.waitFor(() => expect(texts(f.events)).toEqual(["x"]))
    f.ctl.abort()
    await f.done
    expect(afters[0]).toBeNull()
    expect(wm.map.get("other")).toBe(7)
    expect(wm.map.get("ses_1")).toBe(2)
  })

  it("goes offline with an explicit error when the server is unreachable", async () => {
    const { url, server } = await serve([() => undefined])
    server.closeAllConnections()
    server.close()
    const f = run(url, { max: 2, delayMs: () => 1 })
    const err = await f.done
    expect(err?.message).toContain("unreachable")
    expect(f.states).toEqual(["reconnecting", "reconnecting", "offline"])
  })
})
