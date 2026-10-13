export * as ClientSocket from "./client-socket.js"

import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Context, Effect, Layer, Schema } from "effect"

/**
 * Live client connections.
 *
 * A client subscribes to a machine (its session list) or to one session (its
 * live transcript). Subscriptions are the fan-out key, so a machine's events
 * reach only the clients that asked for them.
 */
export interface ClientData {
  /** Bun allows one websocket handler per server, so both kinds declare which they are. */
  readonly kind: "client"
  readonly accountID: string
  readonly loginSessionID: string
  readonly label: string | undefined
  subscriptions: Set<string>
  lastPong: number
  /** Consecutive frames the runtime refused to buffer. */
  dropped: number
  heartbeat: ReturnType<typeof setInterval> | undefined
}

export interface Ticket {
  readonly accountID: string
  readonly loginSessionID: string
  readonly expiresAt: number
}

export interface Interface {
  readonly attach: (socket: Bun.ServerWebSocket<ClientData>) => Effect.Effect<void>
  readonly detach: (socket: Bun.ServerWebSocket<ClientData>) => Effect.Effect<void>
  readonly subscribe: (socket: Bun.ServerWebSocket<ClientData>, key: string) => Effect.Effect<void>
  readonly unsubscribe: (socket: Bun.ServerWebSocket<ClientData>, key: string) => Effect.Effect<void>
  readonly send: (socket: Bun.ServerWebSocket<ClientData>, frame: RemoteFrame.ToClient) => Effect.Effect<void>
  /** Fan-out to the clients watching one machine, optionally narrowed to a session. */
  readonly publish: (machineID: string, sessionID: string | undefined, frame: RemoteFrame.ToClient) => Effect.Effect<number>
  readonly presence: (machineID: string, status: RemoteFrame.Presence["status"]) => Effect.Effect<void>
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
/** Frames the runtime refused to buffer before the client is told to resync. */
export const dropBudget = 8

export const sessionKey = (machineID: string, sessionID: string) => `${machineID}/${sessionID}`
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

    const subscribe: Interface["subscribe"] = (socket, key) =>
      Effect.sync(() => void socket.data.subscriptions.add(key))

    const unsubscribe: Interface["unsubscribe"] = (socket, key) =>
      Effect.sync(() => void socket.data.subscriptions.delete(key))

    /**
     * Sends, and treats the runtime's own backpressure signal as the bound.
     * `sendText` reports a negative status when the frame could not be buffered;
     * a client that keeps missing frames is told to resync rather than being
     * left with a silently incomplete view.
     */
    const send: Interface["send"] = (socket, frame) =>
      Effect.sync(() => {
        const status = socket.sendText(JSON.stringify(frame))
        if (status < 0) {
          socket.data.dropped += 1
          if (socket.data.dropped >= dropBudget) {
            socket.sendText(
              JSON.stringify({ t: "resync_required", reason: "queue_overflow" } satisfies RemoteFrame.ResyncRequired),
            )
            socket.close(1013, "too many undelivered frames")
          }
          return
        }
        socket.data.dropped = 0
      })

    const publish: Interface["publish"] = (machineID, sessionID, frame) =>
      Effect.sync(() => {

        const keys = [machineKey(machineID), ...(sessionID === undefined ? [] : [sessionKey(machineID, sessionID)])]
        let delivered = 0
        for (const socket of connections) {
          if (!keys.some((key) => socket.data.subscriptions.has(key))) continue
          const status = socket.sendText(JSON.stringify(frame))
          if (status < 0) {
            socket.data.dropped += 1
            if (socket.data.dropped >= dropBudget) {
              socket.sendText(
                JSON.stringify({ t: "resync_required", reason: "queue_overflow" } satisfies RemoteFrame.ResyncRequired),
              )
              socket.close(1013, "too many undelivered frames")
              continue
            }
          } else {
            socket.data.dropped = 0
          }
          delivered += 1
        }
        return delivered
      })

    const presence: Interface["presence"] = (machineID, status) =>
      publish(machineID, undefined, { t: "presence", machine_id: machineID, status })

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
      send,
      publish,
      presence,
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
  Effect.runPromise(effect.pipe(Effect.catchCause((cause) => Effect.logWarning("Client frame failed", { cause })))).catch(
    () => undefined,
  )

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
      void Effect.runPromise(wiring.clients.attach(socket)).catch(() => socket.close(1011, "internal error"))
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
          await keepAlive(
            wiring.clients.subscribe(
              socket,
              frame.session_id === undefined
                ? machineKey(frame.machine_id)
                : sessionKey(frame.machine_id, frame.session_id),
            ),
          )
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
      void Effect.runPromise(wiring.clients.detach(socket)).catch(() => undefined)
    },
  }
}
