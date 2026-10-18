export * as Link from "./link.js"

import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Deferred, Effect, Option, Queue, Schema, Scope } from "effect"
import { RemoteClient, TransportError } from "./client.js"
import type { Enrollment } from "./enrollment.js"
import { Identity } from "./identity.js"
import { Outbox } from "./outbox.js"

/**
 * The machine end of the link.
 *
 * The connector dials out, never listens: there is no inbound port on a user's
 * machine, and a machine behind NAT is the normal case rather than the
 * exception. Every connection starts by signing a fresh server nonce, so a
 * captured upgrade is worth nothing to whoever captured it.
 *
 * Reconnection is deliberate about *why* the link dropped. A revoked machine
 * stops — retrying would be noise the account cannot act on. A heartbeat
 * timeout just needs a new nonce. Neither is a session failure: the sessions
 * are still running locally, and the next snapshot says so.
 */
export class LinkError extends Schema.TaggedError<LinkError>()("RemoteLinkError", {
  message: Schema.String,
  cause: Schema.optional(Schema.Defect()),
}) {}

export interface CloseInfo {
  readonly code: number
  readonly reason: string
}

export interface Snapshot {
  readonly workspaces: ReadonlyArray<RemoteFrame.Workspace>
  readonly sessions: ReadonlyArray<RemoteFrame.Session>
}

export interface Handlers {
  /** A relayed request from a client, by way of the control plane. */
  readonly onRequest?: (frame: RemoteFrame.Request) => Effect.Effect<RemoteFrame.Response>
  /** The control plane cannot serve a client's cursor any more. */
  readonly onResync?: (frame: RemoteFrame.ResyncRequired) => Effect.Effect<void>
  /**
   * Attaches the machine's producers for the life of a connection.
   *
   * It runs after hello, the snapshot and the outbox have gone out: a live
   * frame must not overtake the index a client reads first, or the buffered
   * activity that fills the gap it arrived across. The scope is the
   * connection's, so an ended connection detaches whatever it attached. The
   * effect is called inline, so it registers and returns rather than running
   * for the connection's lifetime.
   */
  readonly onEstablished?: (connection: Connection) => Effect.Effect<void, never, Scope.Scope>
}

export interface Options {
  readonly serverURL: string
  readonly key: Identity.MachineKey
  readonly enrollment: Enrollment.Info
  /** Rebuilt on every connect: a reconnected machine republishes rather than reconciles. */
  readonly snapshot?: () => Effect.Effect<Snapshot, unknown>
  /** Events buffered while the link was down; handed over on every fresh connection. */
  readonly outbox?: Outbox.Interface
  /**
   * The process identity reported in `hello`. One per run by default, so a
   * reconnect after a network blip keeps it and a restart changes it.
   */
  readonly boot?: string
  readonly handlers?: Handlers
  readonly onConnected?: (welcome: RemoteFrame.Welcome) => Effect.Effect<void>
  readonly onDisconnected?: (close: CloseInfo) => Effect.Effect<void>
  readonly backoff?: { readonly initialMs: number; readonly maxMs: number }
  readonly sleep?: (millis: number) => Effect.Effect<void>
}

export interface Connection {
  readonly welcome: RemoteFrame.Welcome
  readonly send: (frame: RemoteFrame.FromMachine) => Effect.Effect<void>
  /** Frames the control plane sends. Shuts down when the socket closes. */
  readonly incoming: Queue.Queue<RemoteFrame.ToMachine>
  /** Resolves once, when the socket closes, with the code the machine acts on. */
  readonly closed: Effect.Effect<CloseInfo>
}

const defaultBackoff = { initialMs: 500, maxMs: 30_000 }

/** Opens the socket URL for a machine, carrying the nonce and its signature. */
export function socketURL(serverURL: string, nonceID: string, signature: string): string {
  const url = new URL(RemoteFrame.machineSocketPath, serverURL.endsWith("/") ? serverURL : `${serverURL}/`)
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:"
  url.searchParams.set(RemoteFrame.nonceQuery, nonceID)
  url.searchParams.set(RemoteFrame.signatureQuery, signature)
  return url.toString()
}

/**
 * Exponential backoff with full jitter: a fleet that lost the same control
 * plane must not come back in lockstep.
 */
export function nextDelay(attempt: number, options = defaultBackoff): number {
  const ceiling = Math.min(options.maxMs, options.initialMs * 2 ** Math.max(0, attempt - 1))
  return Math.round(ceiling / 2 + Math.random() * (ceiling / 2))
}

const decodeToMachine = Schema.decodeUnknownOption(RemoteFrame.ToMachine)

/** One connection attempt. The caller owns the scope. */
export const connect = (options: Options): Effect.Effect<Connection, LinkError | TransportError, Scope.Scope> =>
  Effect.gen(function* () {
    const client = RemoteClient.make({ baseUrl: options.serverURL })
    const challenge = yield* client.machineChallenge({
      public_key: options.key.publicKey,
      algorithm: options.key.algorithm,
    })
    const url = socketURL(options.serverURL, challenge.nonce_id, Identity.signPayload(options.key, challenge.nonce))

    const incoming = yield* Queue.unbounded<RemoteFrame.ToMachine>()
    const greeted = yield* Deferred.make<RemoteFrame.Welcome>()
    const closed = yield* Deferred.make<CloseInfo>()

    let socket: WebSocket | undefined
    yield* Effect.tryPromise({
      try: () =>
        new Promise<void>((resolve, reject) => {
          const opening = new WebSocket(url)
          socket = opening
          opening.addEventListener("open", () => resolve())
          opening.addEventListener("error", () => reject(new Error("the machine socket could not be opened")))
        }),
      catch: (cause) => new LinkError({ message: "Could not reach the control plane", cause }),
    })

    const live = socket
    if (live === undefined) return yield* Effect.die(new Error("the machine socket was lost while opening"))

    // Bun's WebSocket client is callback-based; the queue is the handoff into
    // Effect, so the connection reads as a stream instead of as callbacks.
    live.addEventListener("message", (event) => {
      const decoded = decodeToMachine(JSON.parse(String(event.data)))
      if (Option.isNone(decoded)) return
      if (decoded.value.t === "welcome") Effect.runSync(Deferred.succeed(greeted, decoded.value))
      else Queue.offerUnsafe(incoming, decoded.value)
    })

    const settle = (info: CloseInfo) =>
      Effect.runSync(Deferred.succeed(closed, info).pipe(Effect.andThen(Queue.shutdown(incoming))))
    live.addEventListener("close", (event) => settle({ code: event.code, reason: event.reason ?? "" }))
    live.addEventListener("error", () => settle({ code: RemoteFrame.closeCodes.unauthorized, reason: "socket error" }))

    yield* Effect.addFinalizer(() =>
      Effect.sync(() => {
        if (live.readyState === WebSocket.OPEN || live.readyState === WebSocket.CONNECTING) live.close()
      }),
    )

    const welcome = yield* Deferred.await(greeted).pipe(
      // A control plane that accepts the upgrade and then says nothing is not a
      // connection; treat it as a failed attempt rather than a live link.
      Effect.timeout("10 seconds"),
      Effect.mapError(() => new LinkError({ message: "The control plane did not greet the machine" })),
    )

    return {
      welcome,
      send: (frame) => Effect.sync(() => live.send(JSON.stringify(frame))),
      incoming,
      closed: Deferred.await(closed),
    } satisfies Connection
  })

/**
 * Runs the link until it is interrupted or the machine is revoked.
 *
 * Meant to be forked into a long-lived scope: staying connected is the whole
 * job, so this effect does not finish on any healthy path.
 */
export const run = (options: Options): Effect.Effect<void, never, Scope.Scope> =>
  Effect.gen(function* () {
    const sleep = options.sleep ?? ((millis: number) => Effect.sleep(millis))
    // One identity per process. A reconnect reuses it; a restart cannot, which
    // is exactly what the control plane needs to tell the two apart.
    const connecting = { ...options, boot: options.boot ?? crypto.randomUUID() }
    let attempt = 0

    while (true) {
      const outcome = yield* session(connecting).pipe(Effect.scoped, Effect.option)

      if (Option.isNone(outcome)) {
        attempt += 1
        yield* Effect.logWarning(`Machine link attempt ${attempt} failed; retrying`)
      } else if (outcome.value.code === RemoteFrame.closeCodes.revoked) {
        // The account unpaired this machine. Local sessions keep running; this
        // process simply stops trying to reach an account that no longer wants it.
        yield* Effect.logInfo(`Machine unpaired (${outcome.value.reason || "revoked"}); the link will not reconnect`)
        return
      } else {
        attempt = outcome.value.established ? 0 : attempt + 1
        if (options.onDisconnected !== undefined) yield* options.onDisconnected(outcome.value)
        yield* Effect.logInfo(`Machine link closed (${outcome.value.code}); reconnecting`)
      }

      yield* sleep(nextDelay(attempt === 0 ? 1 : attempt, options.backoff))
    }
  })

interface SessionOutcome extends CloseInfo {
  readonly established: boolean
}

/** One connected session: greet, publish, serve frames, then report why it ended. */
const session = (options: Options): Effect.Effect<SessionOutcome, unknown, Scope.Scope> =>
  Effect.gen(function* () {
    const link = yield* connect(options)
    if (options.onConnected !== undefined) yield* options.onConnected(link.welcome)

    yield* link.send({
      t: "hello",
      v: RemoteFrame.Version,
      machine_id: options.enrollment.machineID,
      ...(options.boot === undefined ? {} : { boot: options.boot }),
    })

    if (options.snapshot !== undefined) {
      const snapshot = yield* options
        .snapshot()
        .pipe(
          Effect.catchCause((cause) =>
            Effect.logWarning("Could not read the local snapshot; publishing an empty one", { cause }).pipe(
              Effect.as({ workspaces: [], sessions: [] } satisfies Snapshot),
            ),
          ),
        )
      const revision = Date.now()
      yield* link.send({ t: "snapshot", kind: "workspaces", revision, data: snapshot.workspaces })
      yield* link.send({ t: "snapshot", kind: "sessions", revision, data: snapshot.sessions })
    }

    if (options.outbox !== undefined) {
      // Buffered activity is handed over after the index, so a client sees the
      // session list before the events that moved it.
      yield* drainOutbox(options.outbox, link.send).pipe(
        Effect.catchCause((cause) =>
          Effect.logWarning("Could not hand over the outbox; it stays for the next connection", { cause }),
        ),
      )
    }

    // Producers attach only now: not before hello and the snapshot, so their
    // frames cannot overtake the index, and not before the outbox, so a live
    // frame cannot be mistaken for the one that follows the buffered activity.
    if (options.handlers?.onEstablished !== undefined) yield* options.handlers.onEstablished(link)

    // Serve frames until the socket closes, whichever happens first.
    yield* Effect.raceFirst(
      Queue.take(link.incoming).pipe(
        Effect.flatMap((frame) => serve(frame, link, options)),
        Effect.forever,
      ),
      link.closed,
    ).pipe(Effect.catchCause(() => Effect.void))

    const close = yield* link.closed
    return { established: true, code: close.code, reason: close.reason }
  })

/** How many buffered frames one handover sends before the next connection picks the rest up. */
export const outboxBatch = 256

/**
 * Hands the frames produced while the link was down to the control plane,
 * oldest first, with the drop marker ahead of them: a client told to resync may
 * resync twice, but it must not splice a transcript around a hole.
 *
 * A frame is acknowledged once it is on the wire, not once a client applied it.
 * That is a deliberate bound: the durable transcript is the machine's message
 * projection, so a frame lost to a socket that died mid-flush costs live
 * activity, never history.
 */
export const drainOutbox = (
  outbox: Outbox.Interface,
  send: (frame: RemoteFrame.FromMachine) => Effect.Effect<void>,
): Effect.Effect<void> =>
  Effect.gen(function* () {
    while (true) {
      const batch = yield* outbox.read(outboxBatch)
      if (batch.resync) {
        yield* send({ t: "resync_required", reason: "queue_overflow" })
        yield* outbox.resyncReported
      }
      if (batch.frames.length === 0) return
      for (const entry of batch.frames) yield* send(entry.frame)
      yield* outbox.ack(batch.frames.map((entry) => entry.seq))
    }
  })

const serve = (frame: RemoteFrame.ToMachine, link: Connection, options: Options): Effect.Effect<void> => {
  switch (frame.t) {
    case "ping":
      // The server's heartbeat: answer it or the link is dropped for being dead.
      return link.send({ t: "pong" })
    case "revoked":
      return Effect.void
    case "resync_required":
      return options.handlers?.onResync === undefined ? Effect.void : options.handlers.onResync(frame)
    case "req": {
      const handler = options.handlers?.onRequest
      if (handler === undefined)
        return link.send({
          t: "res",
          id: frame.id,
          ok: false,
          error: { code: "unsupported", message: "this machine serves no relayed methods yet" },
        })
      return handler(frame).pipe(
        Effect.catchCause((cause) =>
          Effect.logWarning("Relayed request failed", { cause }).pipe(
            Effect.as({
              t: "res" as const,
              id: frame.id,
              ok: false as const,
              error: { code: "internal" },
            }),
          ),
        ),
        Effect.flatMap((response) => link.send(response)),
      )
    }
    case "welcome":
      return Effect.void
  }
}
