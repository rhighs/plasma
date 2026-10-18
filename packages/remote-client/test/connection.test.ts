import { AnchorStore } from "@supercode/remote-client/anchor-store"
import { Connection } from "@supercode/remote-client/connection"
import { Lifecycle } from "@supercode/remote-client/lifecycle"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
import { describe, expect, test } from "bun:test"

type FakeSocket = Connection.SocketLike & {
  readonly sent: ReadonlyArray<string>
  readonly closed: () => boolean
  readonly emit: (type: "open" | "message" | "close" | "error", event?: Connection.SocketEvent) => void
}

function fakeSocket(): FakeSocket {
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
    send: (data) => void sent.push(data),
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
  const statuses: string[] = []
  const connection = Connection.open({
    url: "https://remote.test",
    ticket: async () => "tkt_1",
    onFrame: (frame) => void frames.push(frame),
    onStatus: (status) => void statuses.push(status),
    open: () => {
      const socket = fakeSocket()
      sockets.push(socket)
      return socket
    },
    reconnectDelay: 0,
    idleTimeout: 5_000,
    ...overrides,
  })
  return { connection, sockets, frames, statuses }
}

async function until(condition: () => boolean, timeout = 2_000) {
  const deadline = Date.now() + timeout
  while (!condition()) {
    if (Date.now() > deadline) throw new Error("condition was never satisfied")
    await new Promise((resolve) => setTimeout(resolve, 1))
  }
}

const entries = (connection: Connection.Connection) => connection.history().map((progress) => progress.data)

describe("the client socket", () => {
  test("carries the ticket and switches scheme with the control plane", () => {
    const secure = new URL(Connection.socketURL("https://remote.example.com/base", "tkt_1"))
    expect(secure.protocol).toBe("wss:")
    expect(secure.pathname).toBe("/api/remote/client/connect")
    expect(secure.searchParams.get("ticket")).toBe("tkt_1")

    const local = new URL(Connection.socketURL("http://127.0.0.1:3000/", "tkt_2"))
    expect(local.protocol).toBe("ws:")
    expect(local.pathname).toBe("/api/remote/client/connect")
  })

  test("connects, drops, reconnects, and resumes from the stored anchor", async () => {
    const anchors = AnchorStore.make()
    await anchors.record("mach_1", "ses_1", "msg_9")
    const { connection, sockets, frames } = harness({ anchors })
    connection.subscribe("mach_1", "ses_1")

    await until(() => sockets.length === 1)
    greet(sockets[0])
    await until(() => connection.status() === "connected")

    // The subscription replays the anchor the client already holds.
    expect(JSON.parse(sockets[0].sent.at(-1) ?? "")).toEqual({
      t: "sub",
      machine_id: "mach_1",
      session_id: "ses_1",
      anchor: "msg_9",
    })

    // A live event reaches the caller.
    const event = { t: "evt", session_id: "ses_1", event: { type: "session.updated" } } satisfies RemoteFrame.Event
    sockets[0].emit("message", { data: JSON.stringify(event) })
    await until(() => frames.some((frame) => frame.t === "evt"))

    sockets[0].emit("close", { code: 1006, reason: "gone" })
    await until(() => connection.status() === "reconnecting")

    // The reconnect is a fresh ticket and a fresh socket, with the same subscription.
    await until(() => sockets.length === 2)
    greet(sockets[1])
    await until(() => connection.status() === "connected")
    expect(sockets[1].sent.map((frame) => JSON.parse(frame))).toContainEqual({
      t: "sub",
      machine_id: "mach_1",
      session_id: "ses_1",
      anchor: "msg_9",
    })

    expect(entries(connection).map((entry) => entry.status)).toEqual([
      "connecting",
      "connected",
      "disconnected",
      "reconnecting",
      "connected",
    ])
    connection.dispose()
  })

  test("answers the server heartbeat and ignores frames it cannot decode", async () => {
    const { connection, sockets, frames } = harness()
    await until(() => sockets.length === 1)
    greet(sockets[0])
    await until(() => connection.status() === "connected")

    sockets[0].emit("message", { data: JSON.stringify({ t: "ping" }) })
    await until(() => sockets[0].sent.includes(JSON.stringify({ t: "pong" })))
    // The heartbeat is transport plumbing, not content.
    expect(frames.every((frame) => frame.t !== "ping")).toBe(true)

    sockets[0].emit("message", { data: "not json" })
    sockets[0].emit("message", { data: JSON.stringify({ t: "something.else" }) })
    await new Promise((resolve) => setTimeout(resolve, 5))
    expect(connection.status()).toBe("connected")
    expect(frames).toEqual([welcome])
    connection.dispose()
  })

  test("the idle timeout detects a half-open link and reconnects", async () => {
    const { connection, sockets } = harness({ idleTimeout: 20 })
    await until(() => sockets.length === 1)
    greet(sockets[0])
    await until(() => connection.status() === "connected")

    // Nothing arrives, which is what a socket that died during suspension looks like.
    await until(() => sockets.length === 2)
    expect(sockets[0].closed()).toBe(true)
    expect(entries(connection).some((entry) => entry.error === "Client socket stalled")).toBe(true)
    connection.dispose()
  })

  test("closes on background and reopens on foreground", async () => {
    const lifecycle = controllable()
    const { connection, sockets } = harness({ lifecycle: lifecycle.adapter })
    await until(() => sockets.length === 1)
    greet(sockets[0])
    await until(() => connection.status() === "connected")

    lifecycle.emit("background")
    expect(connection.status()).toBe("connecting")
    expect(sockets[0].closed()).toBe(true)
    await new Promise((resolve) => setTimeout(resolve, 10))
    expect(sockets.length).toBe(1)

    lifecycle.emit("foreground")
    await until(() => sockets.length === 2)
    greet(sockets[1])
    await until(() => connection.status() === "connected")
    connection.dispose()
  })

  test("a foreground return after a quiet socket drops it instead of trusting it", async () => {
    const lifecycle = controllable()
    const { connection, sockets } = harness({ lifecycle: lifecycle.adapter, foregroundIdleThreshold: 20 })
    await until(() => sockets.length === 1)
    greet(sockets[0])
    await until(() => connection.status() === "connected")

    // The socket looks open but nothing has arrived for longer than the threshold.
    await new Promise((resolve) => setTimeout(resolve, 30))
    lifecycle.emit("foreground")
    await until(() => sockets.length === 2)
    expect(sockets[0].closed()).toBe(true)
    connection.dispose()
  })

  test("sending is refused while the socket is not up", async () => {
    const { connection, sockets } = harness({ ticket: async () => "tkt_1" })
    expect(connection.send({ t: "pong" })).toBe(false)
    await until(() => sockets.length === 1)
    expect(connection.send({ t: "pong" })).toBe(false)
    greet(sockets[0])
    await until(() => connection.status() === "connected")
    expect(connection.send({ t: "pong" })).toBe(true)
    connection.dispose()
  })

  test("stops reconnecting when ticket minting reports a revoked login", async () => {
    const revoked = { _tag: "UnauthorizedError", message: "This device was revoked" }
    let terminal: unknown
    let tickets = 0
    const { connection, sockets } = harness({
      ticket: async () => {
        tickets += 1
        throw revoked
      },
      isTerminal: (error) =>
        typeof error === "object" && error !== null && "_tag" in error && error._tag === "UnauthorizedError",
      onTerminal: (error) => {
        terminal = error
      },
    })

    await until(() => terminal === revoked)
    await new Promise((resolve) => setTimeout(resolve, 5))

    expect(tickets).toBe(1)
    expect(sockets).toHaveLength(0)
    expect(entries(connection).map((entry) => entry.status)).toEqual(["connecting", "disconnected"])
    connection.dispose()
  })
})

/** A lifecycle adapter whose transitions the test drives. */
function controllable() {
  let listener: ((state: Lifecycle.State) => void) | undefined
  const adapter: Lifecycle.Adapter = {
    subscribe: (next) => {
      listener = next
      return () => {
        listener = undefined
      }
    },
  }
  return {
    adapter,
    emit: (state: Lifecycle.State) => listener?.(state),
  }
}
