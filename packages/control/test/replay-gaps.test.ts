import { ClientSocket } from "@supercode/control/client-socket"
import { ControlConfig } from "@supercode/control/config"
import { Database } from "@supercode/control/db"
import { Machines } from "@supercode/control/machines"
import { MachineSocket } from "@supercode/control/socket"
import { Registry } from "@supercode/control/registry"
import { Relay } from "@supercode/control/relay"
import { Replay } from "@supercode/control/replay"

const windowLimitForTest = 200
const maxPagesForTest = 25
import { makeAppLayer } from "@supercode/control/server"
import { RemoteFrame } from "@supercode/schema/remote-frame"
import { describe, expect, test } from "bun:test"
import { Effect } from "effect"

/**
 * Replay under loss: duplicates, holes, overflow and a restarted machine.
 *
 * The machine is not faked as a service — the relay call is injected, which is
 * the boundary the control plane actually owns — and the client sockets are
 * plain websocket-shaped objects, because what is under test is the boundary
 * that decides what a client is told, not Bun's socket plumbing.
 */
const machineID = "mch_1"
const sessionID = "sc_1"
const key = ClientSocket.sessionKey(machineID, sessionID)

const run = <A>(effect: Effect.Effect<A, never>) => Effect.runPromise(effect)

interface Fake {
  readonly socket: Bun.ServerWebSocket<ClientSocket.ClientData>
  readonly frames: RemoteFrame.ToClient[]
  readonly closed: () => { readonly code: number; readonly reason: string } | undefined
  readonly refuseNext: (count: number) => void
}

/** A client socket whose sends can be refused, like a full send queue. */
const fake = (options: { refuse?: number } = {}): Fake => {
  const frames: RemoteFrame.ToClient[] = []
  let closed: { code: number; reason: string } | undefined
  let refusals = options.refuse ?? 0
  const socket = {
    data: {
      kind: "client",
      accountID: "acc_1",
      loginSessionID: "ls_1",
      label: undefined,
      subscriptions: new Set<string>(),
      anchors: new Map<string, string>(),
      lastPong: Date.now(),
      dropped: 0,
      holes: new Set<string>(),
      heartbeat: undefined,
    } satisfies ClientSocket.ClientData,
    sendText: (text: string) => {
      // The runtime reports a negative status for a frame it refused to buffer.
      if (refusals > 0) {
        refusals -= 1
        return -1
      }
      frames.push(JSON.parse(text) as RemoteFrame.ToClient)
      return text.length
    },
    close: (code: number, reason?: string) => void (closed = { code, reason: reason ?? "" }),
  }
  return {
    socket: socket as unknown as Bun.ServerWebSocket<ClientSocket.ClientData>,
    frames,
    closed: () => closed,
    refuseNext: (count) => void (refusals = count),
  }
}

type Answer = { readonly ok: true; readonly data: unknown } | { readonly ok: false; readonly code: string }

const harness = async (answer: (input: Replay.RequestInput) => Answer) => {
  const clients = await run(ClientSocket.make())
  const requests: Replay.RequestInput[] = []
  const request: Replay.Request = (input) => {
    requests.push(input)
    const next = answer(input)
    return Effect.succeed(
      next.ok
        ? ({ t: "res", id: `rq_${requests.length}`, ok: true, data: next.data } as RemoteFrame.Response)
        : ({ t: "res", id: `rq_${requests.length}`, ok: false, error: { code: next.code } } as RemoteFrame.Response),
    )
  }
  const replay = await run(Replay.make({ clients, request }))
  return { clients, replay, requests }
}

const live = (seq: number): RemoteFrame.Event => liveIn(sessionID, seq)

const liveIn = (session: string, seq: number): RemoteFrame.Event => ({
  t: "evt",
  session_id: session,
  event_seq: seq,
  event: { type: "session.message", seq },
})

/** A page of named messages ending at `end`, as the local server would page them. */
const page = (end: number, size: number) => ({
  messages: Array.from({ length: size }, (_, index) => ({ id: `msg_${end - size + index + 1}` })),
  anchor: `msg_${end}`,
})

/** Attaches and subscribes, which is what the socket handlers do on open and `sub`. */
const watch = async (
  clients: ClientSocket.Interface,
  watcher: Fake,
  subscriptionKey: string,
  anchor?: string,
) => {
  await run(clients.attach(watcher.socket))
  await run(clients.subscribe(watcher.socket, subscriptionKey, anchor))
}

const subscribe = (clients: ClientSocket.Interface, watcher: Fake, anchor: string) =>
  watch(clients, watcher, key, anchor)

/** Frames as the client would read them: live sequence numbers and windows by content. */
const transcript = (watcher: Fake) =>
  watcher.frames.map((frame) => {
    if (frame.t !== "evt") return frame.t
    if (frame.event_seq !== undefined) return `live:${frame.event_seq}`
    const messages = (frame.event as { messages: ReadonlyArray<{ id: string }> }).messages
    return `window:${messages.map((message) => message.id).join(",")}`
  })

describe("replay and anchor gaps", () => {
  test("a duplicate or replayed frame is applied at most once", async () => {
    const { clients, replay } = await harness(() => ({ ok: true, data: { messages: [] } }))
    const watcher = fake()
    await subscribe(clients, watcher, "msg_1")

    await run(replay.event(machineID, live(1)))
    await run(replay.event(machineID, live(1)))
    // An older frame arriving after a newer one is a replay, not a merge.
    await run(replay.event(machineID, live(0)))
    await run(replay.event(machineID, live(2)))

    expect(transcript(watcher)).toEqual(["live:1", "live:2"])
  })

  test("an anchor the machine cannot serve is a resync with the anchor reason", async () => {
    const { clients, replay, requests } = await harness(() => ({ ok: false, code: "anchor_unavailable" }))
    const watcher = fake()
    await subscribe(clients, watcher, "msg_gone")

    await run(
      replay.open(watcher.socket, { t: "sub", machine_id: machineID, session_id: sessionID, anchor: "msg_gone" }),
    )

    expect(requests[0]).toMatchObject({
      machineID,
      method: "session.messages",
      params: { sessionID, anchor: "msg_gone" },
    })
    expect(watcher.frames).toEqual([
      { t: "resync_required", machine_id: machineID, session_id: sessionID, reason: "anchor_unavailable" },
    ])
    // The spent anchor is dropped, so a later hole is not retried against it.
    expect((await run(clients.watchers(machineID, sessionID)))[0]?.anchor).toBeUndefined()
  })

  test("a session the machine no longer knows reads the same as an unservable anchor", async () => {
    for (const code of ["session_not_found", "unsupported"]) {
      const { clients, replay } = await harness(() => ({ ok: false, code }))
      const watcher = fake()
      await subscribe(clients, watcher, "msg_1")
      await run(
        replay.open(watcher.socket, { t: "sub", machine_id: machineID, session_id: sessionID, anchor: "msg_1" }),
      )
      expect(watcher.frames).toEqual([
        { t: "resync_required", machine_id: machineID, session_id: sessionID, reason: "anchor_unavailable" },
      ])
    }
  })

  test("a machine that cannot be reached stays quiet: presence is the signal, not a false resync", async () => {
    const clients = await run(ClientSocket.make())
    const request: Replay.Request = () =>
      Effect.fail(new Relay.RelayError({ code: "machine_offline", message: "the machine is not connected" }))
    const replay = await run(Replay.make({ clients, request }))
    const watcher = fake()
    await subscribe(clients, watcher, "msg_1")
    await run(
      replay.open(watcher.socket, { t: "sub", machine_id: machineID, session_id: sessionID, anchor: "msg_1" }),
    )
    expect(watcher.frames).toEqual([])
  })

  test("a window asked for while the machine was away is served when it returns", async () => {
    let reachable = false
    const clients = await run(ClientSocket.make())
    const request: Replay.Request = () =>
      reachable
        ? Effect.succeed({
            t: "res",
            id: "rq_1",
            ok: true,
            data: { messages: [{ id: "msg_2" }], anchor: "msg_2" },
          } as RemoteFrame.Response)
        : Effect.fail(new Relay.RelayError({ code: "machine_offline", message: "the machine is not connected" }))
    const replay = await run(Replay.make({ clients, request }))
    const watcher = fake()
    await subscribe(clients, watcher, "msg_1")
    await run(
      replay.open(watcher.socket, { t: "sub", machine_id: machineID, session_id: sessionID, anchor: "msg_1" }),
    )
    expect(watcher.frames).toEqual([])

    reachable = true
    await run(replay.machineOnline(machineID))
    expect(transcript(watcher)).toEqual(["window:msg_2"])
  })

  test("a hole triggers a forward refetch from the anchor rather than a merged frame", async () => {
    const { clients, replay, requests } = await harness(() => ({
      ok: true,
      data: { messages: [{ id: "msg_2" }, { id: "msg_3" }], anchor: "msg_3" },
    }))
    const watcher = fake()
    await subscribe(clients, watcher, "msg_1")
    await run(replay.event(machineID, live(1)))

    // seq 2 is never delivered; seq 3 must not be spliced in as if it followed 1.
    await run(replay.event(machineID, live(3)))

    expect(requests).toHaveLength(1)
    expect(requests[0]?.params).toMatchObject({ sessionID, anchor: "msg_1" })
    expect(transcript(watcher)).toEqual(["live:1", "window:msg_2,msg_3"])
    // The refetched window advanced the resumable point past the hole.
    expect((await run(clients.watchers(machineID, sessionID)))[0]?.anchor).toBe("msg_3")
    await run(replay.event(machineID, live(4)))
    expect(transcript(watcher)).toEqual(["live:1", "window:msg_2,msg_3", "live:4"])
  })

  test("an overflowing client is told to resync with the queue reason", async () => {
    const { clients, replay } = await harness(() => ({ ok: true, data: { messages: [] } }))
    const watcher = fake({ refuse: 1 })
    await subscribe(clients, watcher, "msg_1")

    // The first refused frame is lost, and the notice is the next thing queued.
    await run(replay.event(machineID, live(1)))
    expect(watcher.frames).toEqual([{ t: "resync_required", session_id: sessionID, reason: "queue_overflow" }])
    expect(watcher.closed()).toBeUndefined()
  })

  test("a notice the queue also refused is made as soon as the queue drains", async () => {
    const { clients, replay } = await harness(() => ({ ok: true, data: { messages: [] } }))
    const watcher = fake({ refuse: 2 })
    await subscribe(clients, watcher, "msg_1")

    // The frame and the notice that answered it are both refused.
    await run(replay.event(machineID, live(1)))
    expect(watcher.frames).toEqual([])

    // The queue drains: the next frame goes out, and the still-unannounced
    // hole is told before the stream can look whole again.
    await run(replay.event(machineID, live(2)))
    expect(transcript(watcher)).toEqual(["live:2", "resync_required"])
  })

  test("a client that never reads is closed at the budget, not left believing it is current", async () => {
    const { clients, replay } = await harness(() => ({ ok: true, data: { messages: [] } }))
    const watcher = fake({ refuse: Number.MAX_SAFE_INTEGER })
    await subscribe(clients, watcher, "msg_1")

    for (let seq = 1; seq <= ClientSocket.dropBudget; seq += 1) await run(replay.event(machineID, live(seq)))

    expect(watcher.closed()).toEqual({ code: 1013, reason: "too many undelivered frames" })
  })

  test("two clients on one session converge across duplicates, a hole and live frames", async () => {
    const { clients, replay } = await harness(() => ({
      ok: true,
      data: { messages: [{ id: "msg_2" }, { id: "msg_3" }], anchor: "msg_3" },
    }))
    const first = fake()
    const second = fake()
    await subscribe(clients, first, "msg_1")
    await subscribe(clients, second, "msg_1")

    for (const seq of [1, 2, 2, 1, 4]) await run(replay.event(machineID, live(seq)))
    await run(replay.event(machineID, live(5)))

    // The hole is served to both from the same window, live frames keep order,
    // and neither client is told anything the other was not.
    expect(transcript(first)).toEqual(["live:1", "live:2", "window:msg_2,msg_3", "live:5"])
    expect(transcript(second)).toEqual(transcript(first))
  })

  test("a restarted machine and a machine-side overflow are distinguishable resync reasons", async () => {
    const { clients, replay } = await harness(() => ({ ok: true, data: { messages: [] } }))
    const onSession = fake()
    const onMachine = fake()
    await subscribe(clients, onSession, "msg_1")
    await watch(clients, onMachine, ClientSocket.machineKey(machineID))

    await run(replay.restart(machineID))
    const restarted = {
      t: "resync_required",
      machine_id: machineID,
      reason: "machine_restarted",
    } as const satisfies RemoteFrame.ResyncRequired
    expect(onSession.frames).toEqual([restarted])
    expect(onMachine.frames).toEqual([restarted])

    await run(
      replay.marker(machineID, {
        t: "resync_required",
        machine_id: machineID,
        session_id: sessionID,
        reason: "queue_overflow",
      }),
    )
    expect(onSession.frames.at(-1)).toEqual({
      t: "resync_required",
      machine_id: machineID,
      session_id: sessionID,
      reason: "queue_overflow",
    })
  })

  test("a subscription without an anchor is live only, and asks the machine for nothing", async () => {
    const { clients, replay, requests } = await harness(() => ({ ok: true, data: { messages: [] } }))
    const watcher = fake()
    await watch(clients, watcher, key)

    await run(replay.open(watcher.socket, { t: "sub", machine_id: machineID, session_id: sessionID }))
    await run(replay.event(machineID, live(1)))

    expect(requests).toEqual([])
    expect(transcript(watcher)).toEqual(["live:1"])
  })
})

describe("machine boot identity", () => {
  const databaseUrl = process.env.CONTROL_TEST_DATABASE_URL

  const settings: ControlConfig.Info = {
    databaseUrl: databaseUrl ?? "",
    publicBaseUrl: "https://remote.test",
    sessionSecret: "test-secret-that-is-long-enough-for-the-check",
    hostname: "127.0.0.1",
    port: 0,
    pairingTtlSeconds: 600,
    accessTokenTtlSeconds: 900,
    refreshTokenTtlDays: 30,
  }

  test.skipIf(databaseUrl === undefined)(
    "a hello with a new boot is a restart; the same boot is a reconnect",
    async () => {
      const restarts: string[] = []
      const markers: RemoteFrame.ResyncRequired[] = []
      await Effect.runPromise(
        Effect.gen(function* () {
          const db = yield* Database.Service
          yield* db.migrate
          yield* Effect.promise(() =>
            db.sql.unsafe(
              `TRUNCATE audit_event, rate_limit, machine_nonce, pairing_request, machine_key, machine, login_session, account CASCADE`,
            ),
          ).pipe(Effect.orDie)
          const sockets = yield* MachineSocket.Service
          const machines = yield* Machines.Service
          const registry = yield* Registry.Service
          const handler = MachineSocket.handlers(
            {
              sockets,
              machines,
              registry,
              onRestart: (machine) => Effect.sync(() => void restarts.push(machine)),
              onResync: (_machine, frame) => Effect.sync(() => void markers.push(frame)),
            },
            { heartbeatMs: 60_000 },
          )

          const socket = {
            data: {
              kind: "machine",
              machineID,
              accountID: "acc_1",
              name: "studio",
              lastPong: Date.now(),
              heartbeat: undefined,
            },
            sendText: () => undefined,
            close: () => undefined,
          }
          const say = (frame: unknown) =>
            Effect.promise(async () => {
              await handler.message?.(socket as never, JSON.stringify(frame))
            })

          yield* say({ t: "hello", v: RemoteFrame.Version, machine_id: machineID, boot: "boot_1" })
          expect(restarts).toEqual([])
          // A reconnect during the same process is not a restart.
          yield* say({ t: "hello", v: RemoteFrame.Version, machine_id: machineID, boot: "boot_1" })
          expect(restarts).toEqual([])
          yield* say({ t: "hello", v: RemoteFrame.Version, machine_id: machineID, boot: "boot_2" })
          expect(restarts).toEqual([machineID])

          yield* say({ t: "resync_required", machine_id: machineID, reason: "queue_overflow" })
          expect(markers).toEqual([{ t: "resync_required", machine_id: machineID, reason: "queue_overflow" }])
        }).pipe(Effect.provide(makeAppLayer(settings))),
      )
    },
  )

  test("a hole larger than one page is replayed page by page, not truncated", async () => {
    // Three pages behind the anchor: 200, 200, then a short one that ends it.
    const pages = [page(200, windowLimitForTest), page(400, windowLimitForTest), page(450, 50)]
    let served = 0
    const { clients, replay, requests } = await harness(() => {
      const next = pages[served]
      served += 1
      return { ok: true, data: next }
    })
    const watcher = fake()
    await subscribe(clients, watcher, "msg_0")

    await run(replay.open(watcher.socket, { t: "sub", machine_id: machineID, session_id: sessionID, anchor: "msg_0" }))

    // One request per page, each continuing from where the last one stopped.
    expect(requests.map((request) => request.params.anchor)).toEqual(["msg_0", "msg_200", "msg_400"])
    const windows = transcript(watcher).filter((entry) => entry.startsWith("window:"))
    expect(windows.map((entry) => entry.split(",").length)).toEqual([windowLimitForTest, windowLimitForTest, 50])
    expect(windows[2]?.endsWith("msg_450")).toBe(true)

    // The resumable point is the end of the hole, so a later live frame is continuous.
    const watchers = await run(clients.watchers(machineID, sessionID))
    expect(watchers[0]?.anchor).toBe("msg_450")
  })

  test("a hole beyond the replay budget is announced, not silently cut short", async () => {
    // Every page full and advancing, so the walk only stops at the budget.
    const { clients, replay, requests } = await harness((input) => {
      const from = Number(String(input.params.anchor).replace("msg_", ""))
      return { ok: true, data: page(from + windowLimitForTest, windowLimitForTest) }
    })
    const watcher = fake()
    await subscribe(clients, watcher, "msg_0")

    await run(replay.open(watcher.socket, { t: "sub", machine_id: machineID, session_id: sessionID, anchor: "msg_0" }))

    expect(requests).toHaveLength(maxPagesForTest)
    const resync = watcher.frames.find((frame) => frame.t === "resync_required")
    expect(resync).toMatchObject({ reason: "anchor_unavailable" })
    // Nothing is resumable, so the next live frame cannot look continuous.
    expect((await run(clients.watchers(machineID, sessionID)))[0]?.anchor).toBeUndefined()
  })

  test("a hole is announced for the subscription that lost the frame", async () => {
    const other = "sc_2"
    const { clients } = await harness(() => ({ ok: true, data: { messages: [], anchor: undefined } }))
    const watcher = fake()
    await watch(clients, watcher, key, "msg_0")
    await watch(clients, watcher, ClientSocket.sessionKey(machineID, other), "msg_0")

    // The first session's frame is refused; the second session's frame drains the queue.
    watcher.refuseNext(1)
    await run(clients.publish(machineID, sessionID, liveIn(sessionID, 5)))
    await run(clients.publish(machineID, other, liveIn(other, 5)))

    const notices = watcher.frames.filter((frame) => frame.t === "resync_required")
    // The notice must name the session whose frame was lost. Naming the session
    // that happened to drain the queue leaves the first one silently holed.
    expect(notices).toHaveLength(1)
    expect(notices[0]).toMatchObject({ session_id: sessionID, reason: "queue_overflow" })
  })
})