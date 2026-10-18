export * as ClientSocket from "./client-socket.js"

import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Context, Effect, Layer, Schema } from "effect"
import { SecurityLog } from "./security/log.js"

/**
 * Live client connections.
 *
 * A client subscribes to a machine (its session list) or to one session (its
 * live transcript). Subscriptions are the fan-out key, so a machine's events
 * reach only the clients that asked for them.
 *
 * A subscription also carries the last message the client holds — its replay
 * anchor — and this service is where that anchor lives for as long as the
 * subscription does. The anchor is not a second cursor format: it is the
 * client's own message id, stored so a refetch can name where to resume from.
 */
export interface ClientData {
  /** Bun allows one websocket handler per server, so both kinds declare which they are. */
  readonly kind: "client"
  readonly accountID: string
  readonly loginSessionID: string
  readonly label: string | undefined
  subscriptions: Set<string>
  /** The last message each subscription holds, keyed like `subscriptions`. */
  anchors: Map<string, string>
  lastPong: number
  /** Consecutive frames the runtime refused to buffer. */
  dropped: number
  /**
   * Subscription keys with a hole the client has not been told about yet.
   *
   * A hole belongs to a subscription, not to a connection: refusing one
   * session's frame says nothing about the machine list the same socket is
   * also watching, so the notices are tracked per key and one is sent for each.
   */
  holes: Set<string>
  heartbeat: ReturnType<typeof setInterval> | undefined
}

export interface Ticket {
  readonly accountID: string
  readonly loginSessionID: string
  readonly expiresAt: number
}

/** One live subscription, with the anchor its client holds for it. */
export interface Watcher {
  readonly socket: Bun.ServerWebSocket<ClientData>
  readonly sessionID: string
  readonly anchor: string | undefined
}

export interface Interface {
  readonly attach: (socket: Bun.ServerWebSocket<ClientData>) => Effect.Effect<void>
  readonly detach: (socket: Bun.ServerWebSocket<ClientData>) => Effect.Effect<void>
  readonly subscribe: (socket: Bun.ServerWebSocket<ClientData>, key: string, anchor?: string) => Effect.Effect<void>
  readonly unsubscribe: (socket: Bun.ServerWebSocket<ClientData>, key: string) => Effect.Effect<void>
  /** Advances the anchor a subscription resumes from. `undefined` forgets it. */
  readonly setAnchor: (
    socket: Bun.ServerWebSocket<ClientData>,
    key: string,
    anchor: string | undefined,
  ) => Effect.Effect<void>
  /** Every session subscription for a machine, optionally narrowed to one session. */
  readonly watchers: (machineID: string, sessionID?: string) => Effect.Effect<ReadonlyArray<Watcher>>
  readonly send: (socket: Bun.ServerWebSocket<ClientData>, frame: RemoteFrame.ToClient) => Effect.Effect<void>
  /** Fan-out to the clients watching one machine, optionally narrowed to a session. */
  readonly publish: (
    machineID: string,
    sessionID: string | undefined,
    frame: RemoteFrame.ToClient,
  ) => Effect.Effect<number>
  /** Tells the clients watching a machine that their window must be refetched. */
  readonly resync: (
    machineID: string,
    reason: RemoteFrame.ResyncRequired["reason"],
    sessionID?: string,
  ) => Effect.Effect<number>
  readonly presence: (machineID: string, status: RemoteFrame.Presence["status"]) => Effect.Effect<void>
  /**
   * Closes every socket opened by one login session, so revoking a device
   * stops its stream now rather than at token expiry. The close code says the
   * credential is gone; the reason says which credential.
   */
  readonly revokeSession: (loginSessionID: string, reason: string) => Effect.Effect<number>
  /** Closes every socket subscribed to a machine, for unpairing. */
  readonly revokeMachine: (machineID: string, reason: string) => Effect.Effect<number>
  readonly issueTicket: (input: { readonly accountID: string; readonly loginSessionID: string }) => Effect.Effect<{
    readonly ticket: string
    readonly expires_in: number
  }>
  readonly consumeTicket: (ticket: string) => Effect.Effect<Ticket | undefined>
  readonly count: Effect.Effect<number>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/control/ClientSocket") {}

export const heartbeatMs = 15_000
const ticketTTLSeconds = 60
/** Consecutive frames the runtime refused to buffer before the client is closed. */
export const dropBudget = 8

/**
 * A hole in the whole socket rather than in one subscription. Every subscriber
 * heals it the same way — by refetching from its own anchor — so the notice
 * carries no session.
 */
export const socketWideHole = "*"

export const sessionKey = (machineID: string, sessionID: string) => `${machineID}/${sessionID}`

/** The session a subscription key names, or undefined for a machine-scoped one. */
export function sessionOfKey(key: string): string | undefined {
  if (key === socketWideHole) return undefined
  const separator = key.lastIndexOf("/")
  if (separator === -1) return undefined
  const session = key.slice(separator + 1)
  return session === "*" ? undefined : session
}
export const machineKey = (machineID: string) => `${machineID}/*`

const randomTicket = () => Buffer.from(crypto.getRandomValues(new Uint8Array(24))).toString("base64url")

export function make(): Effect.Effect<Interface, never> {
  return Effect.sync(() => {
    const connections = new Set<Bun.ServerWebSocket<ClientData>>()
    const tickets = new Map<string, Ticket>()

    const attach: Interface["attach"] = (socket) => Effect.sync(() => void connections.add(socket))

    const detach: Interface["detach"] = (socket) =>
      Effect.sync(() => {
        if (socket.data.heartbeat !== undefined) clearInterval(socket.data.heartbeat)
        connections.delete(socket)
      })

    const subscribe: Interface["subscribe"] = (socket, key, anchor) =>
      Effect.sync(() => {
        socket.data.subscriptions.add(key)
        if (anchor !== undefined) socket.data.anchors.set(key, anchor)
      })

    const unsubscribe: Interface["unsubscribe"] = (socket, key) =>
      Effect.sync(() => {
        socket.data.subscriptions.delete(key)
        socket.data.anchors.delete(key)
        socket.data.holes.delete(key)
      })

    const setAnchor: Interface["setAnchor"] = (socket, key, anchor) =>
      Effect.sync(() => {
        if (anchor === undefined) socket.data.anchors.delete(key)
        else socket.data.anchors.set(key, anchor)
      })

    /**
     * Sends one frame, and treats the runtime's own backpressure signal as the
     * bound. `sendText` reports a negative status when the frame could not be
     * buffered, and a frame that was not buffered will never reach the client:
     * from that moment its view has a hole, so the hole is announced with
     * `resync_required` and a client that keeps missing frames is closed rather
     * than fed a stream it is silently not receiving.
     *
     * The announcement is retried rather than assumed — the queue that refused
     * a frame can refuse the notice too — and it is made once per burst, not
     * once per dropped frame.
     */
    const notice = (socket: Bun.ServerWebSocket<ClientData>, sessionID?: string) =>
      socket.sendText(
        JSON.stringify({
          t: "resync_required",
          ...(sessionID === undefined ? {} : { session_id: sessionID }),
          reason: "queue_overflow",
        } satisfies RemoteFrame.ResyncRequired),
      ) >= 0

    /**
     * Announces every hole this socket has not been told about yet, and forgets
     * the ones that got through. The queue that refused a frame can refuse the
     * notice too, so a notice that does not land stays queued for the next
     * chance rather than being lost.
     */
    const flushHoles = (socket: Bun.ServerWebSocket<ClientData>) => {
      for (const holed of Array.from(socket.data.holes)) {
        if (notice(socket, sessionOfKey(holed))) socket.data.holes.delete(holed)
      }
    }

    const deliver = (
      socket: Bun.ServerWebSocket<ClientData>,
      frame: RemoteFrame.ToClient,
      keys: ReadonlyArray<string>,
    ) => {
      if (socket.data.dropped >= dropBudget) return false
      const status = socket.sendText(JSON.stringify(frame))
      if (status >= 0) {
        // The queue has room again. Anything that was refused while it was full
        // is announced now, because the next frame will look continuous.
        flushHoles(socket)
        socket.data.dropped = 0
        return true
      }
      socket.data.dropped += 1
      // A frame with no subscription behind it — a presence change, say — is a
      // hole in the whole socket, which every subscriber heals by refetching.
      if (keys.length === 0) socket.data.holes.add(socketWideHole)
      for (const key of keys) socket.data.holes.add(key)
      flushHoles(socket)
      if (socket.data.dropped >= dropBudget) socket.close(1013, "too many undelivered frames")
      return false
    }

    const send: Interface["send"] = (socket, frame) =>
      Effect.sync(() => {
        deliver(socket, frame, [])
      })

    const publish: Interface["publish"] = (machineID, sessionID, frame) =>
      Effect.sync(() => {
        const keys = [machineKey(machineID), ...(sessionID === undefined ? [] : [sessionKey(machineID, sessionID)])]
        let delivered = 0
        for (const socket of connections) {
          const matched = keys.filter((key) => socket.data.subscriptions.has(key))
          if (matched.length === 0) continue
          if (deliver(socket, frame, matched)) delivered += 1
        }
        return delivered
      })

    const resync: Interface["resync"] = (machineID, reason, sessionID) =>
      Effect.sync(() => {
        const frame = {
          t: "resync_required",
          machine_id: machineID,
          ...(sessionID === undefined ? {} : { session_id: sessionID }),
          reason,
        } satisfies RemoteFrame.ResyncRequired
        const prefix = `${machineID}/`
        let delivered = 0
        for (const socket of connections) {
          // A resync that names no session is machine-scoped, so every
          // subscription on that machine is affected; each matched key is
          // recorded, and one notice is then sent per subscription that missed it.
          const matched = Array.from(socket.data.subscriptions).filter((key) =>
            sessionID === undefined
              ? key === machineKey(machineID) || key.startsWith(prefix)
              : key === machineKey(machineID) || key === sessionKey(machineID, sessionID),
          )
          if (matched.length === 0) continue
          if (deliver(socket, frame, matched)) delivered += 1
        }
        return delivered
      })

    const watchers: Interface["watchers"] = (machineID, sessionID) =>
      Effect.sync(() => {
        const found: Watcher[] = []
        const prefix = `${machineID}/`
        for (const socket of connections) {
          for (const key of socket.data.subscriptions) {
            if (!key.startsWith(prefix)) continue
            const watched = key.slice(prefix.length)
            // A machine-wide subscription lists sessions; it holds no anchor.
            if (watched === "*") continue
            if (sessionID !== undefined && watched !== sessionID) continue
            found.push({ socket, sessionID: watched, anchor: socket.data.anchors.get(key) })
          }
        }
        return found
      })

    const presence: Interface["presence"] = (machineID, status) =>
      publish(machineID, undefined, { t: "presence", machine_id: machineID, status }).pipe(Effect.asVoid)

    const closeMatching = (predicate: (socket: Bun.ServerWebSocket<ClientData>) => boolean, reason: string) =>
      Effect.sync(() => {
        let closed = 0
        for (const socket of connections) {
          if (!predicate(socket)) continue
          socket.close(RemoteFrame.closeCodes.revoked, reason)
          closed += 1
        }
        return closed
      })

    const revokeSession: Interface["revokeSession"] = (loginSessionID, reason) =>
      closeMatching((socket) => socket.data.loginSessionID === loginSessionID, reason)

    const revokeMachine: Interface["revokeMachine"] = (machineID, reason) =>
      closeMatching(
        (socket) => Array.from(socket.data.subscriptions).some((key) => key.startsWith(`${machineID}/`)),
        reason,
      )

    const issueTicket: Interface["issueTicket"] = (input) =>
      Effect.sync(() => {
        const now = Date.now()
        // Drop what has expired rather than letting a long-lived process
        // accumulate tickets nobody will redeem.
        for (const [key, value] of tickets) if (value.expiresAt <= now) tickets.delete(key)
        const ticket = randomTicket()
        tickets.set(ticket, { ...input, expiresAt: now + ticketTTLSeconds * 1000 })
        return { ticket, expires_in: ticketTTLSeconds }
      })

    const consumeTicket: Interface["consumeTicket"] = (ticket) =>
      Effect.sync(() => {
        const found = tickets.get(ticket)
        if (found === undefined) return undefined
        tickets.delete(ticket)
        return found.expiresAt > Date.now() ? found : undefined
      })

    return {
      attach,
      detach,
      subscribe,
      unsubscribe,
      setAnchor,
      watchers,
      send,
      publish,
      resync,
      presence,
      revokeSession,
      revokeMachine,
      issueTicket,
      consumeTicket,
      count: Effect.sync(() => connections.size),
    } satisfies Interface
  })
}

export const layer = Layer.effect(Service, make())

const decodeFromClient = Schema.decodeUnknownOption(RemoteFrame.FromClient)

/**
 * Runs one frame's work without letting it end the connection.
 *
 * A rejected promise out of a Bun message handler closes the socket, and the
 * client is left with a dead link and no reason — which is exactly what an
 * Effect that throws during construction used to do here. One bad frame is a
 * bad frame, not a broken session.
 */
const keepAlive = (effect: Effect.Effect<unknown, unknown>) =>
  SecurityLog.runIsolated(
    effect.pipe(Effect.catchCause((cause) => Effect.logWarning("Client frame failed", { cause }))),
  ).catch(() => undefined)

export interface Wiring {
  readonly clients: Interface
  readonly onRequest: (input: {
    readonly socket: Bun.ServerWebSocket<ClientData>
    readonly frame: RemoteFrame.Request
  }) => Effect.Effect<void>
  readonly onSubscribe?: (input: {
    readonly socket: Bun.ServerWebSocket<ClientData>
    readonly frame: RemoteFrame.Subscribe
  }) => Effect.Effect<void>
}

/** Bun's WebSocket callbacks for the client side of the relay. */
export function handlers(wiring: Wiring, options: { heartbeatMs?: number } = {}): Bun.WebSocketHandler<ClientData> {
  const interval = options.heartbeatMs ?? heartbeatMs
  const beat = (socket: Bun.ServerWebSocket<ClientData>) => {
    if (Date.now() - socket.data.lastPong > interval * 2) {
      socket.close(RemoteFrame.closeCodes.heartbeatTimeout, "heartbeat timeout")
      return
    }
    socket.sendText(JSON.stringify({ t: "ping" } satisfies RemoteFrame.ToClient))
  }

  return {
    data: {} as ClientData,

    open(socket) {
      socket.sendText(
        JSON.stringify({
          t: "welcome",
          v: RemoteFrame.Version,
          heartbeat_ms: interval,
          server_time: Date.now(),
          generation: 0,
        } satisfies RemoteFrame.Welcome),
      )
      socket.data.heartbeat = setInterval(() => beat(socket), interval)
      void SecurityLog.runIsolated(wiring.clients.attach(socket)).catch(() => socket.close(1011, "internal error"))
    },

    async message(socket, raw) {
      const text = typeof raw === "string" ? raw : raw.toString("utf8")
      let parsed: unknown
      try {
        parsed = JSON.parse(text)
      } catch {
        return
      }
      const decoded = decodeFromClient(parsed)
      if (decoded._tag === "None") return
      const frame = decoded.value

      switch (frame.t) {
        case "pong":
          socket.data.lastPong = Date.now()
          return
        case "sub": {
          const key =
            frame.session_id === undefined
              ? machineKey(frame.machine_id)
              : sessionKey(frame.machine_id, frame.session_id)
          await keepAlive(wiring.clients.subscribe(socket, key, frame.anchor))
          if (wiring.onSubscribe !== undefined) await keepAlive(wiring.onSubscribe({ socket, frame }))
          return
        }
        case "unsub": {
          await keepAlive(
            wiring.clients.unsubscribe(
              socket,
              frame.session_id === undefined
                ? machineKey(frame.machine_id)
                : sessionKey(frame.machine_id, frame.session_id),
            ),
          )
          return
        }
        case "req": {
          await keepAlive(wiring.onRequest({ socket, frame }))
          return
        }
      }
    },

    close(socket) {
      void SecurityLog.runIsolated(wiring.clients.detach(socket)).catch(() => undefined)
    },
  }
}
