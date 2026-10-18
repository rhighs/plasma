export * as Pump from "./pump.js"

import { RemoteFrame } from "@supercode/schema/remote-frame"
import { NonNegativeInt } from "@supercode/schema/schema"
import { Effect, Option, Ref, Schema, Scope } from "effect"
import { nextDelay } from "./link.js"
import { Outbox } from "./outbox.js"

/**
 * The connector's producer: the local server's volatile event stream, turned
 * into frames the control plane can fan out.
 *
 * The stream is volatile by contract. It has no cursor, a slow consumer
 * overflows and fails it, and events published while nobody is subscribed are
 * simply gone. The pump therefore promises no continuity, and it does not
 * pretend to:
 *
 * - A durable session event carries the server's own per-session sequence
 *   (`durable.seq`), which becomes the frame's `event_seq`; the control plane
 *   uses exactly that to notice a hole and refetch from each client's anchor.
 *   An ephemeral event has no sequence and is marked `ephemeral`, so it is
 *   applied as it arrives and never mistaken for replayable history.
 * - A frame lost to a socket that closes under it is not chased: the control
 *   plane refetches every watcher's window when a machine comes back online,
 *   which is also what heals the gap. Chasing it would mean a second delivery
 *   path for one frame, which is how duplicates are born.
 * - When the stream the pump holds ends after delivering anything, a hole is
 *   owed. The pump sends `resync_required` with the `queue_overflow` reason
 *   once the link is up — immediately when it already is, and at attach when
 *   the hole happened while the control plane was unreachable. Frames produced
 *   in the meantime are in the outbox, in order, so the buffer and the marker
 *   together read as "these arrived, then the stream was lost".
 *
 * Only session events become frames. The frame names the session its stream
 * belongs to, and an event about a project, a plugin or a machine has no
 * session to name; those are the snapshot's and the reads' business, and
 * inventing a session for them would put a lie on the wire.
 */
export interface Source {
  /** One subscription. The caller aborts through `signal`; the iterator fails when the stream overflows. */
  readonly subscribe: (options: {
    readonly signal: AbortSignal
    /** The stream dropped one event for exceeding its size limit; the stream itself continues. */
    readonly onOversized: () => void
  }) => AsyncIterable<unknown>
}

export interface Options {
  readonly source: Source
  readonly outbox: Outbox.Interface
  /** The reconnect curve; the link's own by default, so one outage has one shape. */
  readonly backoff?: { readonly initialMs: number; readonly maxMs: number }
  readonly sleep?: (millis: number) => Effect.Effect<void>
}

/** The frame sender of one live connection: the link's `send`, in practice. */
export type Send = (frame: RemoteFrame.FromMachine) => Effect.Effect<void>

export interface Interface {
  /**
   * Routes frames through one live link for as long as the scope lasts.
   * A connection that ends detaches its own sender; a finalizer arriving
   * late must not unhook a newer connection.
   */
  readonly attach: (send: Send) => Effect.Effect<void, never, Scope.Scope>
  /** Subscribes to the local stream, forever. Meant to be forked into a long-lived scope. */
  readonly run: Effect.Effect<void, never, Scope.Scope>
}

/**
 * The envelope fields a frame needs. The payload travels verbatim — the
 * control plane treats it as opaque and a client narrows it — so this decode
 * reads only what has to be true for the frame to be honest about itself.
 */
const Envelope = Schema.Struct({
  type: Schema.String,
  data: Schema.Record(Schema.String, Schema.Unknown),
  durable: Schema.optional(
    Schema.Struct({
      aggregateID: Schema.String,
      seq: NonNegativeInt,
    }),
  ),
})
const decodeEnvelope = Schema.decodeUnknownOption(Envelope)

/**
 * One local event as one link frame, or nothing when it is not a session
 * event. The session id is read from the payload because both the session
 * events and the permission events name theirs there, and it is the same id
 * the client subscribes with.
 */
export function frameOf(event: unknown): RemoteFrame.Event | undefined {
  const envelope = decodeEnvelope(event)
  if (Option.isNone(envelope)) return undefined
  const sessionID = envelope.value.data["sessionID"]
  if (typeof sessionID !== "string" || sessionID === "") return undefined
  const durable = envelope.value.durable
  return {
    t: "evt",
    session_id: sessionID,
    ...(durable === undefined ? { ephemeral: true } : { event_seq: durable.seq }),
    event,
  }
}

export const make = (options: Options): Effect.Effect<Interface> =>
  Effect.gen(function* () {
    const sleep = options.sleep ?? ((millis: number) => Effect.sleep(millis))
    // The live link's sender; absent while the control plane is unreachable,
    // which is the whole condition for buffering instead of sending.
    const live = yield* Ref.make<Option.Option<Send>>(Option.none())
    // True while the control plane has not been told about a hole.
    const owed = yield* Ref.make(false)

    const flush = Effect.gen(function* () {
      const sender = yield* Ref.get(live)
      if (Option.isNone(sender) || !(yield* Ref.get(owed))) return
      // Sent before cleared: a crash between the two repeats the marker, which
      // a client can survive — clearing first would lose it, which is not the
      // same mistake.
      yield* sender.value({ t: "resync_required", reason: "queue_overflow" }).pipe(
        Effect.tap(() => Ref.set(owed, false)),
        Effect.catchCause((cause) => Effect.logWarning("Could not report a stream hole; it stays owed", { cause })),
      )
    })

    const owe = Effect.gen(function* () {
      yield* Ref.set(owed, true)
      yield* flush
    })

    const route = (frame: RemoteFrame.Event) =>
      Effect.gen(function* () {
        const sender = yield* Ref.get(live)
        if (Option.isNone(sender)) return yield* options.outbox.append(frame).pipe(Effect.asVoid)
        return yield* sender.value(frame)
      })

    /** One subscription, until its stream ends; returns how many events it delivered. */
    const follow = Effect.gen(function* () {
      const controller = new AbortController()
      const oversized = yield* Ref.make(false)
      const delivered = yield* Ref.make(0)
      // Pulled by hand rather than through `Stream.fromAsyncIterable`: that
      // channel waits, uninterruptibly, for a parked iterator to return, which
      // would leave a shutdown that lands between events hung forever. Abort
      // is the teardown contract (`Source.subscribe`), and a pull that lands
      // after an abort is a promise nobody waits on.
      const iterator = options.source
        .subscribe({
          signal: controller.signal,
          // The client reports a dropped event on a synchronous callback, the
          // way the link's own socket listeners hand their facts over.
          onOversized: () => Effect.runSync(Ref.set(oversized, true)),
        })
        [Symbol.asyncIterator]()

      yield* Effect.gen(function* () {
        while (true) {
          const item = yield* Effect.tryPromise({ try: () => iterator.next(), catch: (cause) => cause })
          // A drop the client's parser reported while this pull was in flight
          // is a hole, and it is announced before anything after it can look
          // continuous — including the item this pull just returned.
          if (yield* Ref.get(oversized)) {
            yield* Ref.set(oversized, false)
            yield* owe
          }
          if (item.done === true) return
          yield* Ref.update(delivered, (count) => count + 1)
          const frame = frameOf(item.value)
          if (frame !== undefined) yield* route(frame)
        }
      }).pipe(
        Effect.ensuring(Effect.sync(() => controller.abort())),
        Effect.catchCause((cause) => Effect.logInfo("The local event stream ended; resubscribing", { cause })),
      )
      return yield* Ref.get(delivered)
    })

    return {
      attach: (send) =>
        Effect.acquireRelease(
          Effect.gen(function* () {
            yield* Ref.set(live, Option.some(send))
            yield* flush
          }),
          () =>
            Ref.update(live, (current) => (Option.isSome(current) && current.value === send ? Option.none() : current)),
        ),
      run: Effect.suspend(() => {
        let failures = 0
        return Effect.gen(function* () {
          while (true) {
            const delivered = yield* follow
            // A stream that delivered nothing and failed is a server that was
            // not there yet; a stream that delivered and ended took something
            // unpublished down with it.
            if (delivered > 0) yield* owe
            failures = delivered > 0 ? 0 : failures + 1
            yield* sleep(nextDelay(Math.max(1, failures), options.backoff))
          }
        })
      }),
    } satisfies Interface
  })
