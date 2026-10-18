import { Link } from "@supercode/remote/link"
import { Outbox } from "@supercode/remote/outbox"
import { Pump } from "@supercode/remote/pump"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
import { describe, expect, test } from "bun:test"
import { Effect, Queue } from "effect"
import { mkdtempSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"

/**
 * The pump against a stand-in for the local server and a real outbox file.
 *
 * The local server is another process, so its stream is the one thing faked —
 * and the fake is deliberately allowed to do what the real one does: end with
 * a failure, end cleanly, or keep running. Everything the pump actually
 * decides (which events become frames, where a frame goes while the control
 * plane is unreachable, what a lost stream leaves behind) runs for real.
 */
const path = (name: string) => join(mkdtempSync(join(tmpdir(), "supercode-remote-pump-")), name)

const durable = (seq: number) => ({
  id: `evt_${seq}`,
  type: "session.text.ended",
  created: 1_000 + seq,
  data: { sessionID: "sc_1", assistantMessageID: "msg_1", ordinal: 0, text: `part ${seq}` },
  durable: { aggregateID: "sc_1", seq, version: 1 },
})

const ephemeral = () => ({
  id: "evt_delta",
  type: "session.text.delta",
  created: 2_000,
  data: { sessionID: "sc_1", assistantMessageID: "msg_1", ordinal: 0, delta: "h" },
})

/** One subscription's script: what it delivers, and how it ends. */
interface Script {
  readonly events: ReadonlyArray<unknown>
  /** Awaited before the events; lets a test hold a reconnect until it is ready for it. */
  readonly open?: () => Promise<void>
  /** Reports one event dropped for exceeding the stream's size limit. */
  readonly oversized?: boolean
  /** Fails the way the local server fails a slow consumer, rather than ending cleanly. */
  readonly overflow?: boolean
  /** Keeps the subscription open afterwards, like a live stream does. */
  readonly hold?: boolean
  /** Resolves once the pump has taken the whole script, i.e. asked for the next event. */
  readonly taken?: () => void
}

const scripts = (list: ReadonlyArray<Script>) => {
  let subscriptions = 0
  const subscribe: Pump.Source["subscribe"] = (options) => {
    const index = subscriptions
    subscriptions += 1
    const script = list[Math.min(index, list.length - 1)]!
    return (async function* () {
      await script.open?.()
      for (const event of script.events) {
        if (options.signal.aborted) return
        yield event
      }
      script.taken?.()
      if (script.oversized === true) options.onOversized()
      if (script.overflow === true) throw new Error("the local event stream overflowed")
      if (script.hold === true) await hold(options.signal)
    })()
  }
  return { source: { subscribe } satisfies Pump.Source, count: () => subscriptions }
}

/** A subscription that stays open until it is aborted, like a live stream. */
const hold = (signal: AbortSignal) =>
  new Promise<void>((resolve) => {
    if (signal.aborted) return resolve()
    signal.addEventListener("abort", () => resolve(), { once: true })
  })

const marker: RemoteFrame.FromMachine = { t: "resync_required", reason: "queue_overflow" }

/** The frame `durable(seq)` is expected to become; the mapping test pins the relation. */
const frame = (seq: number): RemoteFrame.Event => ({
  t: "evt",
  session_id: "sc_1",
  event_seq: seq,
  event: durable(seq),
})

describe("pump frame mapping", () => {
  test("a durable session event keeps its aggregate sequence and its payload verbatim", () => {
    const event = durable(7)
    const mapped = Pump.frameOf(event)
    expect(mapped).toEqual(frame(7))
    // The control plane treats the payload as opaque, so it must not be rebuilt.
    expect(mapped?.event).toBe(event)
  })

  test("an ephemeral event is marked as such rather than given a made-up sequence", () => {
    const event = ephemeral()
    expect(Pump.frameOf(event)).toEqual({ t: "evt", session_id: "sc_1", ephemeral: true, event })
  })

  test("a permission event names its session like every other session-scoped event", () => {
    const event = {
      id: "evt_p",
      type: "permission.asked",
      created: 1,
      data: { id: "per_1", sessionID: "sc_9", action: "read" },
    }
    expect(Pump.frameOf(event)).toMatchObject({ t: "evt", session_id: "sc_9", ephemeral: true })
  })

  test("an event with no session to name is not invented into one", () => {
    expect(Pump.frameOf({ id: "evt_1", type: "project.updated", created: 1, data: { id: "prj_1" } })).toBeUndefined()
    expect(Pump.frameOf({ id: "evt_2", type: "server.connected", data: {} })).toBeUndefined()
    expect(Pump.frameOf({ type: "session.renamed", data: { sessionID: "" } })).toBeUndefined()
    expect(Pump.frameOf("not an event")).toBeUndefined()
    expect(Pump.frameOf(undefined)).toBeUndefined()
  })
})

describe("pump routing", () => {
  test("with no link, frames wait in the outbox and nothing is invented", async () => {
    const taken = Promise.withResolvers<void>()
    const { source } = scripts([
      { events: [durable(1), durable(2)], hold: true, taken: () => taken.resolve(undefined) },
    ])
    const outbox = await Effect.runPromise(Outbox.make(path("outbox.db")))

    await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const pump = yield* Pump.make({ source, outbox, sleep: () => Effect.yieldNow })
          yield* Effect.forkScoped(pump.run, { startImmediately: true })
          yield* Effect.promise(() => taken.promise)
        }),
      ),
    )

    const batch = await Effect.runPromise(outbox.read(10))
    expect(batch.frames.map((entry) => entry.frame)).toEqual([frame(1), frame(2)])
    expect(batch.resync).toBe(false)

    // And what was buffered is what a reconnect hands over, in order.
    const sent: RemoteFrame.FromMachine[] = []
    await Effect.runPromise(Link.drainOutbox(outbox, (frame) => Effect.sync(() => void sent.push(frame))))
    expect(sent).toEqual([frame(1), frame(2)])
    await Effect.runPromise(outbox.close)
  })

  test("a live link takes the frames, and a stream that fails is announced before the next one", async () => {
    const { source, count } = scripts([
      // The project event is not a session event: it must not reach the wire.
      { events: [{ id: "evt_p", type: "project.updated", created: 1, data: {} }, durable(1)], overflow: true },
      { events: [durable(3)], hold: true },
    ])
    const outbox = await Effect.runPromise(Outbox.make(path("outbox.db")))
    const frames = await Effect.runPromise(Queue.unbounded<RemoteFrame.FromMachine>())

    await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const pump = yield* Pump.make({ source, outbox, sleep: () => Effect.yieldNow })
          yield* pump.attach((sent) => Queue.offer(frames, sent).pipe(Effect.asVoid))
          yield* Effect.forkScoped(pump.run, { startImmediately: true })

          expect(yield* Queue.take(frames)).toEqual(frame(1))
          // The stream ended after delivering seq 1, so the control plane is
          // told the stream has a hole before seq 3 arrives as if continuous.
          expect(yield* Queue.take(frames)).toEqual(marker)
          expect(yield* Queue.take(frames)).toEqual(frame(3))
        }),
      ),
    )

    expect(count()).toBe(2)
    // The link was live throughout, so nothing was buffered for a handover.
    expect(await Effect.runPromise(outbox.read(10))).toEqual({ resync: false, frames: [] })
    await Effect.runPromise(outbox.close)
  })

  test("a hole recorded while the link was down is owed until attach, then reported", async () => {
    const taken = Promise.withResolvers<void>()
    const live = Promise.withResolvers<void>()
    const { source } = scripts([
      { events: [durable(1)], overflow: true, taken: () => taken.resolve(undefined) },
      { events: [durable(3)], open: () => live.promise, hold: true },
    ])
    const outbox = await Effect.runPromise(Outbox.make(path("outbox.db")))
    const frames = await Effect.runPromise(Queue.unbounded<RemoteFrame.FromMachine>())

    await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const pump = yield* Pump.make({ source, outbox, sleep: () => Effect.yieldNow })
          yield* Effect.forkScoped(pump.run, { startImmediately: true })
          // The stream is lost, and there is no link to tell: the frame waits
          // in the outbox and the hole stays owed.
          yield* Effect.promise(() => taken.promise)
          expect((yield* outbox.read(10)).frames.map((entry) => entry.frame)).toEqual([frame(1)])

          yield* pump.attach((sent) => Queue.offer(frames, sent).pipe(Effect.asVoid))
          expect(yield* Queue.take(frames)).toEqual(marker)

          live.resolve(undefined)
          expect(yield* Queue.take(frames)).toEqual(frame(3))
        }),
      ),
    )

    await Effect.runPromise(outbox.close)
  })

  test("an event the stream dropped for its size is a hole like any other", async () => {
    // The drop is reported between two events, the way the client's parser
    // reports an oversized event while the next pull is already in flight.
    const source: Pump.Source = {
      subscribe: (options) =>
        (async function* () {
          yield durable(1)
          options.onOversized()
          yield durable(3)
          await hold(options.signal)
        })(),
    }
    const outbox = await Effect.runPromise(Outbox.make(path("outbox.db")))
    const frames = await Effect.runPromise(Queue.unbounded<RemoteFrame.FromMachine>())

    await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const pump = yield* Pump.make({ source, outbox, sleep: () => Effect.yieldNow })
          yield* pump.attach((sent) => Queue.offer(frames, sent).pipe(Effect.asVoid))
          yield* Effect.forkScoped(pump.run, { startImmediately: true })

          expect(yield* Queue.take(frames)).toEqual(frame(1))
          // The stream continues, so the hole is reported without a reconnect —
          // and before the event after the hole, which must not look continuous.
          expect(yield* Queue.take(frames)).toEqual(marker)
          expect(yield* Queue.take(frames)).toEqual(frame(3))
        }),
      ),
    )

    await Effect.runPromise(outbox.close)
  })
})
