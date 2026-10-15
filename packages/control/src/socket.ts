export * as MachineSocket from "./socket.js"

import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Context, Effect, Layer, Schema } from "effect"
import { Database } from "./db.js"
import { SecurityLog } from "./security/log.js"
import { Machines } from "./machines.js"
import { Registry } from "./registry.js"

/**
 * The live machine connections.
 *
 * A machine dials out, proves possession of its key over a single-use nonce at
 * the upgrade, and stays connected. This service owns the registry of those
 * connections and the effect of losing one: an offline machine is a status
 * change, never a session failure — the sessions are still running on that
 * machine and the index still describes them.
 */
export interface SocketData {
  /** Bun allows one websocket handler per server, so both kinds declare which they are. */
  readonly kind: "machine"
  readonly machineID: string
  readonly accountID: string
  readonly name: string
  lastPong: number
  heartbeat: ReturnType<typeof setInterval> | undefined
}

export interface Interface {
  readonly attach: (socket: Bun.ServerWebSocket<SocketData>) => Effect.Effect<void>
  readonly detach: (machineID: string) => Effect.Effect<void>
  readonly send: (machineID: string, frame: RemoteFrame.ToMachine) => Effect.Effect<boolean>
  /** Sends a revocation notice and closes, so the machine stops reconnecting. */
  readonly disconnect: (machineID: string, reason: string) => Effect.Effect<void>
  /**
   * Records the connector process identity. True when this machine was last
   * seen running a different boot: a reconnect with a new boot is a restart,
   * and the in-memory state built under the old one — replay windows, replies
   * still in flight — is gone. The previous boot is kept across disconnects so
   * a restart that happened while the machine was offline is still a restart.
   */
  readonly noteBoot: (machineID: string, boot: string) => Effect.Effect<boolean>
  readonly online: Effect.Effect<ReadonlyArray<string>>
  readonly isOnline: (machineID: string) => Effect.Effect<boolean>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/control/MachineSocket") {}

/** Server-driven heartbeat. The machine must answer with `pong` within two intervals. */
export const heartbeatMs = 15_000

export function make(): Effect.Effect<Interface, never, Database.Service> {
  return Effect.gen(function* () {
    const db = yield* Database.Service
    const connections = new Map<string, Bun.ServerWebSocket<SocketData>>()

    const markStatus = (machineID: string, status: "online" | "offline") =>
      Effect.promise(
        () =>
          db.sql`
            UPDATE machine SET status = ${status}, last_seen_at = ${Date.now()}
            WHERE id = ${machineID} AND revoked_at IS NULL
          `,
      ).pipe(Effect.orDie)

    const attach: Interface["attach"] = (socket) =>
      Effect.gen(function* () {
        const existing = connections.get(socket.data.machineID)
        // One live socket per machine. A stale connection from a sleeping
        // laptop must not keep receiving frames the new one already handled.
        if (existing !== undefined && existing !== socket) {
          if (existing.data.heartbeat !== undefined) clearInterval(existing.data.heartbeat)
          existing.close(RemoteFrame.closeCodes.goingAway, "replaced by a newer connection")
        }
        connections.set(socket.data.machineID, socket)
        yield* markStatus(socket.data.machineID, "online")
        // The machine chooses its own name, so it is never interpolated into a
        // log line — the field allowlist exists to keep machine-supplied text
        // out of the control plane's stdout, and a template string walks
        // straight past it.
        yield* Effect.logInfo(`Machine connected: ${socket.data.machineID}`)
      })

    const detach: Interface["detach"] = (machineID) =>
      Effect.gen(function* () {
        const socket = connections.get(machineID)
        if (socket === undefined) return
        connections.delete(machineID)
        if (socket.data.heartbeat !== undefined) clearInterval(socket.data.heartbeat)
        yield* markStatus(machineID, "offline")
        yield* Effect.logInfo(`Machine disconnected: ${machineID}`)
      })

    const send: Interface["send"] = (machineID, frame) =>
      Effect.sync(() => {
        const socket = connections.get(machineID)
        if (socket === undefined) return false
        socket.sendText(JSON.stringify(frame))
        return true
      })

    const disconnect: Interface["disconnect"] = (machineID, reason) =>
      Effect.gen(function* () {
        const socket = connections.get(machineID)
        if (socket === undefined) return
        // Tell the machine why before closing: a bare close invites a retry
        // loop, and this one must not be retried.
        socket.sendText(JSON.stringify({ t: "revoked", reason } satisfies RemoteFrame.Revoked))
        if (socket.data.heartbeat !== undefined) clearInterval(socket.data.heartbeat)
        socket.close(RemoteFrame.closeCodes.revoked, reason)
        yield* detach(machineID)
      })

    const boots = new Map<string, string>()
    const noteBoot: Interface["noteBoot"] = (machineID, boot) =>
      Effect.sync(() => {
        const previous = boots.get(machineID)
        boots.set(machineID, boot)
        return previous !== undefined && previous !== boot
      })

    return {
      attach,
      detach,
      send,
      disconnect,
      noteBoot,
      online: Effect.sync(() => Array.from(connections.keys())),
      isOnline: (machineID) => Effect.sync(() => connections.has(machineID)),
    } satisfies Interface
  })
}

export const layer = Layer.effect(Service, make())

const decodeFrame = Schema.decodeUnknownOption(RemoteFrame.FromMachine)

export interface Wiring {
  readonly sockets: Interface
  readonly machines: Machines.Interface
  readonly registry: Registry.Interface
  /** A machine's reply to a relayed request. */
  readonly onResponse?: (machineID: string, response: RemoteFrame.Response) => Effect.Effect<void>
  /** A machine's session event, fanned out to subscribed clients. */
  readonly onEvent?: (machineID: string, event: RemoteFrame.Event) => Effect.Effect<void>
  /** A machine restarted: the state a client could resume against is gone. */
  readonly onRestart?: (machineID: string) => Effect.Effect<void>
  /** The machine itself says frames were dropped from its buffer. */
  readonly onResync?: (machineID: string, frame: RemoteFrame.ResyncRequired) => Effect.Effect<void>
  /** A machine left. Everything in flight for it has an unknown outcome. */
  readonly onGone?: (machineID: string) => Effect.Effect<void>
}

/**
 * Bun's WebSocket callbacks. Kept in one place so the runtime coupling — and
 * the fact that these are not Effect fibers — is visible rather than spread
 * through the server.
 */
export function handlers(wiring: Wiring, options: { heartbeatMs?: number } = {}): Bun.WebSocketHandler<SocketData> {
  const interval = options.heartbeatMs ?? heartbeatMs
  const beat = (socket: Bun.ServerWebSocket<SocketData>) => {
    // Two missed intervals is a dead peer, not a slow one.
    if (Date.now() - socket.data.lastPong > interval * 2) {
      socket.close(RemoteFrame.closeCodes.heartbeatTimeout, "heartbeat timeout")
      return
    }
    socket.sendText(JSON.stringify({ t: "ping" } satisfies RemoteFrame.ToMachine))
  }

  return {
    // Bun's type parameter for `ws.data` is declared this way because of a
    // TypeScript limitation; the value itself is assigned at upgrade time.
    data: {} as SocketData,

    open(socket) {
      socket.data.lastPong = Date.now()
      const heartbeat = setInterval(() => beat(socket), interval)
      socket.data.heartbeat = heartbeat
      socket.sendText(
        JSON.stringify({
          t: "welcome",
          v: RemoteFrame.Version,
          heartbeat_ms: interval,
          server_time: Date.now(),
          generation: 0,
        } satisfies RemoteFrame.Welcome),
      )
      void SecurityLog.runIsolated(wiring.sockets.attach(socket)).catch(() => socket.close(1011, "internal error"))
    },

    async message(socket, raw) {
      const text = typeof raw === "string" ? raw : raw.toString("utf8")
      let parsed: unknown
      try {
        parsed = JSON.parse(text)
      } catch {
        return
      }
      const frame = decodeFrame(parsed)
      if (frame._tag === "None") return
      const value = frame.value

      switch (value.t) {
        case "pong": {
          socket.data.lastPong = Date.now()
          return
        }
        case "hello": {
          // The socket is already authenticated; this only has to agree with it.
          if (value.machine_id !== socket.data.machineID) {
            socket.close(RemoteFrame.closeCodes.unauthorized, "machine id does not match the connection")
            return
          }
          if (value.boot !== undefined) {
            const restarted = await SecurityLog.runIsolated(wiring.sockets.noteBoot(socket.data.machineID, value.boot))
            if (restarted && wiring.onRestart !== undefined)
              await SecurityLog.runIsolated(wiring.onRestart(socket.data.machineID)).catch((cause) =>
                SecurityLog.runIsolated(Effect.logWarning("Machine restart handling failed", { cause })),
              )
          }
          return
        }
        case "snapshot": {
          await SecurityLog.runIsolated(
            value.kind === "workspaces"
              ? wiring.registry.replaceWorkspaces(socket.data.machineID, value.revision, value.data)
              : wiring.registry.replaceSessions(socket.data.machineID, value.revision, value.data),
          ).catch((cause) => SecurityLog.runIsolated(Effect.logWarning("Snapshot rejected", { cause })))
          return
        }
        case "res": {
          if (wiring.onResponse !== undefined)
            await SecurityLog.runIsolated(wiring.onResponse(socket.data.machineID, value))
          return
        }
        case "resync_required": {
          if (wiring.onResync !== undefined)
            await SecurityLog.runIsolated(wiring.onResync(socket.data.machineID, value)).catch((cause) =>
              SecurityLog.runIsolated(Effect.logWarning("Machine resync marker failed", { cause })),
            )
          return
        }
        case "evt": {
          if (wiring.onEvent !== undefined) await SecurityLog.runIsolated(wiring.onEvent(socket.data.machineID, value))
          return
        }
      }
    },

    close(socket) {
      if (socket.data.heartbeat !== undefined) clearInterval(socket.data.heartbeat)
      void SecurityLog.runIsolated(
        wiring.sockets
          .detach(socket.data.machineID)
          .pipe(Effect.andThen(wiring.onGone?.(socket.data.machineID) ?? Effect.void)),
      ).catch(() => undefined)
    },
  }
}
