import { Connection } from "@supercode/remote-client/connection"
import { RemoteFrame } from "@supercode/schema/remote-frame"
import { describe, expect, test } from "bun:test"
import { Schema } from "effect"

/**
 * The correlator, driven through the transport seam: a fake socket, so every
 * settlement path — a reply, a refusal, a drop, a reconnect, a resync, the
 * pending cap, disposal — is reached deliberately instead of waited for.
 */

type FakeSocket = Connection.SocketLike & {
  readonly sent: ReadonlyArray<string>
  readonly closed: () => boolean
  readonly emit: (type: "open" | "message" | "close" | "error", event?: Connection.SocketEvent) => void
}

function fakeSocket(beforeSend?: () => void): FakeSocket {
  const listeners = new Map<string, Array<(event: Connection.SocketEvent) => void>>()
  const sent: string[] = []
  let closed = false
  const emit = (type: "open" | "message" | "close" | "error", event: Connection.SocketEvent = {}) => {
    for (const listener of listeners.get(type) ?? []) listener(event)
  }
  return {
    sent,
    closed: () => closed,
    emit,
    send: (data) => {
      beforeSend?.()
      sent.push(data)
    },
    close: () => {
      if (closed) return
      closed = true
      emit("close", { code: 1000, reason: "closed" })
    },
    addEventListener: (type, listener) => {
      listeners.set(type, [...(listeners.get(type) ?? []), listener])
    },
  }
}

const welcome: RemoteFrame.Welcome = { t: "welcome", v: 1, heartbeat_ms: 15_000, server_time: 0, generation: 0 }

function greet(socket: FakeSocket) {
  socket.emit("open")
  socket.emit("message", { data: JSON.stringify(welcome) })
}

function harness(overrides: Partial<Connection.Options> = {}) {
  const sockets: FakeSocket[] = []
  const frames: RemoteFrame.ToClient[] = []
  const connection = Connection.open({
    url: "https://remote.test",
    ticket: async () => "tkt_1",
    onFrame: (frame) => void frames.push(frame),
    open: () => {
      const socket = fakeSocket()
      sockets.push(socket)
      return socket
    },
    reconnectDelay: 0,
    ...overrides,
  })
  return { connection, sockets, frames }
}

async function until(condition: () => boolean, timeout = 2_000) {
  const deadline = Date.now() + timeout
  while (!condition()) {
    if (Date.now() > deadline) throw new Error("condition was never satisfied")
    await new Promise((resolve) => setTimeout(resolve, 1))
  }
}

/** A connected harness, with the live socket in hand. */
async function connected(overrides: Partial<Connection.Options> = {}) {
  const running = harness(overrides)
  await until(() => running.sockets.length === 1)
  greet(running.sockets[0])
  await until(() => running.connection.status() === "connected")
  return { ...running, socket: running.sockets[0] }
}

// Decoded rather than cast, so a frame the client would not be allowed to send
// fails the test instead of passing it a shape the schema never accepted.
const decodeFrame = Schema.decodeUnknownSync(RemoteFrame.FromClient)

const sentFrames = (socket: FakeSocket): ReadonlyArray<RemoteFrame.FromClient> =>
  socket.sent.map((frame) => decodeFrame(JSON.parse(frame)))

const requests = (socket: FakeSocket): ReadonlyArray<RemoteFrame.Request> =>
  sentFrames(socket).filter((frame): frame is RemoteFrame.Request => frame.t === "req")

const reply = (socket: FakeSocket, frame: RemoteFrame.Response) =>
  socket.emit("message", { data: JSON.stringify(frame) })

const connectionLost = {
  outcome: "unknown",
  code: "connection_lost",
  message: "The connection dropped before the machine answered; the outcome is unknown",
} as const

describe("the relay request correlator", () => {
  test("matches each reply to its own request while two are in flight", async () => {
    const { connection, socket, frames } = await connected()

    const first = connection.request({
      machineID: "mach_1",
      method: "session.messages",
      params: { sessionID: "ses_1" },
    })
    const second = connection.request({ machineID: "mach_1", method: "session.list" })
    const sent = requests(socket)
    expect(sent).toHaveLength(2)
    expect(sent[0].id).not.toBe(sent[1].id)
    // The machine id travels inside params, which is where the control plane
    // reads and strips it; the client owns that convention here.
    expect(sent[0].params["machine_id"]).toBe("mach_1")
    expect(sent[1].params).toEqual({ machine_id: "mach_1" })

    let firstSettled = false
    void first.then(() => {
      firstSettled = true
    })

    reply(socket, { t: "res", id: sent[1].id, ok: true, data: { sessions: ["ses_1"] } })
    expect(await second).toEqual({ outcome: "ok", data: { sessions: ["ses_1"] } })
    await new Promise((resolve) => setTimeout(resolve, 5))
    expect(firstSettled).toBe(false)

    reply(socket, { t: "res", id: sent[0].id, ok: true, data: { messages: [{ id: "msg_1" }] } })
    expect(await first).toEqual({ outcome: "ok", data: { messages: [{ id: "msg_1" }] } })
    // A reply is settled by the request that asked; it is not frame-stream
    // content the app would have to match by hand.
    expect(frames.some((frame) => frame.t === "res")).toBe(false)
    connection.dispose()
  })

  test("fails everything in flight on a dropped socket, distinguishably from a refusal", async () => {
    const { connection, socket } = await connected()

    const first = connection.request({
      machineID: "mach_1",
      method: "session.messages",
      params: { sessionID: "ses_1" },
    })
    const second = connection.request({
      machineID: "mach_1",
      method: "session.interrupt",
      params: { sessionID: "ses_1" },
    })
    const refused = connection.request({ machineID: "other", method: "session.list" })
    const sent = requests(socket)

    // A refusal arrives first: a known outcome, and not what a drop looks like.
    reply(socket, {
      t: "res",
      id: sent[2].id,
      ok: false,
      error: { code: "machine_not_found", message: "No such machine" },
    })
    expect(await refused).toEqual({ outcome: "refused", code: "machine_not_found", message: "No such machine" })

    socket.emit("close", { code: 1006, reason: "the network went away" })
    expect(await first).toEqual(connectionLost)
    expect(await second).toEqual(connectionLost)
    connection.dispose()
  })

  test("is uncertain, not failed, when the machine goes away or the relay times out", async () => {
    const { connection, socket } = await connected()

    const gone = connection.request({
      machineID: "mach_1",
      method: "session.prompt",
      params: { sessionID: "ses_1" },
      idem: "msg_9",
    })
    const slow = connection.request({
      machineID: "mach_1",
      method: "session.prompt",
      params: { sessionID: "ses_1" },
      idem: "msg_10",
    })
    const sent = requests(socket)

    reply(socket, {
      t: "res",
      id: sent[0].id,
      ok: false,
      error: { code: "machine_gone", message: "The machine disconnected before answering; the outcome is unknown" },
    })
    reply(socket, {
      t: "res",
      id: sent[1].id,
      ok: false,
      error: { code: "timeout", message: "The machine did not answer in time" },
    })

    expect(await gone).toEqual({
      outcome: "unknown",
      code: "machine_gone",
      message: "The machine disconnected before answering; the outcome is unknown",
    })
    expect(await slow).toEqual({
      outcome: "unknown",
      code: "timeout",
      message: "The machine did not answer in time",
    })
    connection.dispose()
  })

  test("surfaces the control plane's own code rather than a generic failure", async () => {
    const { connection, socket } = await connected()

    const refused = connection.request({ machineID: "mach_1", method: "fs.write" })
    const [sent] = requests(socket)
    reply(socket, {
      t: "res",
      id: sent.id,
      ok: false,
      error: { code: "method_not_allowed", message: "fs.write is not in the relay allowlist" },
    })

    expect(await refused).toEqual({
      outcome: "refused",
      code: "method_not_allowed",
      message: "fs.write is not in the relay allowlist",
    })
    connection.dispose()
  })

  test("re-sends nothing across a reconnect", async () => {
    const { connection, sockets } = await connected()

    const dropped = connection.request({
      machineID: "mach_1",
      method: "session.prompt",
      params: { sessionID: "ses_1", id: "msg_1", text: "hello" },
      idem: "msg_1",
    })
    expect(requests(sockets[0])).toHaveLength(1)

    sockets[0].emit("close", { code: 1006, reason: "gone" })
    expect(await dropped).toEqual(connectionLost)

    // The reconnect rebuilds the socket; the prompt, whose outcome is unknown,
    // must not be sent again by the transport.
    await until(() => sockets.length === 2)
    greet(sockets[1])
    await until(() => connection.status() === "connected")
    await new Promise((resolve) => setTimeout(resolve, 10))
    expect(requests(sockets[1])).toEqual([])
    connection.dispose()
  })

  test("settles in-flight requests when a resync drops the socket", async () => {
    const { connection, sockets, socket } = await connected()

    const dropped = connection.request({ machineID: "mach_1", method: "session.list" })
    expect(requests(socket)).toHaveLength(1)
    connection.resync("App returned to the foreground after the socket went quiet")
    expect(await dropped).toEqual(connectionLost)
    await until(() => sockets.length === 2)
    connection.dispose()
  })

  test("settles everything pending on disposal, and refuses afterwards", async () => {
    const { connection, socket } = await connected()

    const first = connection.request({ machineID: "mach_1", method: "session.list" })
    const second = connection.request({ machineID: "mach_1", method: "session.active" })
    expect(requests(socket)).toHaveLength(2)

    connection.dispose()
    expect(await first).toEqual(connectionLost)
    expect(await second).toEqual(connectionLost)
    expect(await connection.request({ machineID: "mach_1", method: "session.list" })).toEqual({
      outcome: "refused",
      code: "disconnected",
      message: "The client socket is not connected",
    })
  })

  test("refuses a request while the socket is not up, without sending anything", async () => {
    const { connection, sockets } = harness()

    expect(await connection.request({ machineID: "mach_1", method: "session.list" })).toEqual({
      outcome: "refused",
      code: "disconnected",
      message: "The client socket is not connected",
    })

    await until(() => sockets.length === 1)
    // Greeted is what makes the socket usable; a ticket that was accepted but
    // not greeted is not a connection.
    expect(await connection.request({ machineID: "mach_1", method: "session.list" })).toEqual({
      outcome: "refused",
      code: "disconnected",
      message: "The client socket is not connected",
    })
    expect(requests(sockets[0])).toEqual([])
    connection.dispose()
  })

  test("caps pending requests, refusing the newest before it is sent", async () => {
    const { connection, socket } = await connected()

    const inFlight = Array.from({ length: Connection.maxPendingRequests }, (_, index) =>
      connection.request({ machineID: "mach_1", method: "session.list", params: { index } }),
    )
    expect(requests(socket)).toHaveLength(Connection.maxPendingRequests)

    expect(await connection.request({ machineID: "mach_1", method: "session.list" })).toEqual({
      outcome: "refused",
      code: "too_many_pending",
      message: `At most ${Connection.maxPendingRequests} relayed requests can be in flight at once`,
    })
    // The cap refuses the newest caller rather than evicting an older request
    // whose answer is still on its way; nothing was sent for the refused one.
    expect(requests(socket)).toHaveLength(Connection.maxPendingRequests)

    connection.dispose()
    for (const result of await Promise.all(inFlight)) expect(result).toEqual(connectionLost)
  })

  test("carries the caller's idempotency key without confusing it with the correlation id", async () => {
    const { connection, socket } = await connected()

    const params = { sessionID: "ses_1", id: "msg_7", text: "hello" }
    const keyed = connection.request({ machineID: "mach_1", method: "session.prompt", params, idem: "msg_7" })
    const plain = connection.request({ machineID: "mach_1", method: "session.list" })
    const sent = requests(socket)

    expect(sent[0].idem).toBe("msg_7")
    expect(sent[0].id).not.toBe("msg_7")
    expect("idem" in sent[1]).toBe(false)
    // The caller's own params object is not mutated to carry `machine_id` or
    // anything else the relay needs.
    expect(params).toEqual({ sessionID: "ses_1", id: "msg_7", text: "hello" })

    reply(socket, { t: "res", id: sent[0].id, ok: true, data: { admitted: true } })
    reply(socket, { t: "res", id: sent[1].id, ok: true, data: { sessions: [] } })
    expect(await keyed).toEqual({ outcome: "ok", data: { admitted: true } })
    expect(await plain).toEqual({ outcome: "ok", data: { sessions: [] } })
    connection.dispose()
  })

  test("ignores a reply that belongs to no pending request", async () => {
    const { connection, socket } = await connected()

    reply(socket, { t: "res", id: "cr_nobody", ok: false, error: { code: "machine_gone", message: "late" } })
    await new Promise((resolve) => setTimeout(resolve, 5))
    expect(connection.status()).toBe("connected")

    const alive = connection.request({ machineID: "mach_1", method: "session.list" })
    const [sent] = requests(socket)
    reply(socket, { t: "res", id: sent.id, ok: true, data: { sessions: [] } })
    expect(await alive).toEqual({ outcome: "ok", data: { sessions: [] } })
    connection.dispose()
  })

  test("settles a write the socket refuses instead of leaving the request pending", async () => {
    const sockets: FakeSocket[] = []
    let refusing = true
    const connection = Connection.open({
      url: "https://remote.test",
      ticket: async () => "tkt_1",
      onFrame: () => undefined,
      open: () => {
        const socket = fakeSocket(() => {
          if (refusing) throw new Error("WebSocket is already in CLOSING or CLOSED state")
        })
        sockets.push(socket)
        return socket
      },
      reconnectDelay: 0,
    })
    await until(() => sockets.length === 1)
    greet(sockets[0])
    await until(() => connection.status() === "connected")

    expect(await connection.request({ machineID: "mach_1", method: "session.list" })).toEqual({
      outcome: "refused",
      code: "send_failed",
      message: "WebSocket is already in CLOSING or CLOSED state",
    })

    // The refused write left no entry behind: the next request correlates
    // normally rather than the map having lost a slot to a ghost.
    refusing = false
    const alive = connection.request({ machineID: "mach_1", method: "session.list" })
    const [sent] = requests(sockets[0])
    reply(sockets[0], { t: "res", id: sent.id, ok: true, data: { sessions: [] } })
    expect(await alive).toEqual({ outcome: "ok", data: { sessions: [] } })
    connection.dispose()
  })
})
