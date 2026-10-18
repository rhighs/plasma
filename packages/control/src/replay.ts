export * as Replay from "./replay.js"

import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Context, Effect } from "effect"
import { ClientSocket } from "./client-socket.js"
import { Relay } from "./relay.js"

/**
 * The control plane's side of replay: one ordered stream per session, and one
 * forward refetch per client that holds an anchor.
 *
 * Replay is built on the machine's projected message history, not on the raw
 * event log (the CLI-managed server does not retain event payloads by
 * default), so the client's anchor is a message id and the refetch asks the
 * machine for the messages after it. The message projection also survives a
 * machine restart, which is what makes `machine_restarted` a reason to refetch
 * rather than a reason to give up.
 *
 * Live frames are applied at most once. `event_seq` is the per-aggregate
 * sequence the live stream carries, so it is the gap detector: a frame at or
 * behind the high-water mark is a duplicate or an out-of-order replay and is
 * dropped, and a frame that skips ahead is a hole — not something to merge
 * into the stream, because the transcript from the client's anchor is what
 * fills it.
 */
export interface RequestInput {
  readonly machineID: string
  readonly method: string
  readonly params: Readonly<Record<string, unknown>>
}

/** The control plane's relayed-request call, injected so tests can answer it. */
export type Request = (input: RequestInput) => Effect.Effect<RemoteFrame.Response, Relay.RelayError>

export const windowMethod = "session.messages"
/** The local server caps one page at 200; asking for the cap keeps refetches one round trip. */
export const windowLimit = 200
/**
 * How many pages a single refetch will walk before giving up and telling the
 * client to start over. A hole is normally a handful of messages; this bounds
 * the work a very long outage can ask for, and the bound is announced rather
 * than applied silently.
 */
export const maxPages = 25

/** What a machine's answer means for the client that is waiting. */
export type Plan =
  | { readonly kind: "window"; readonly messages: ReadonlyArray<unknown>; readonly anchor: string | undefined }
  | { readonly kind: "resync"; readonly reason: RemoteFrame.ResyncRequired["reason"] }
  | { readonly kind: "skip"; readonly why: string }

export interface Interface {
  /** Answers a fresh subscription: fetch the window forward from its anchor. */
  readonly open: (
    socket: Bun.ServerWebSocket<ClientSocket.ClientData>,
    frame: RemoteFrame.Subscribe,
  ) => Effect.Effect<void>
  /** Applies one machine frame, at most once, and refetches across a hole. */
  readonly event: (machineID: string, frame: RemoteFrame.Event) => Effect.Effect<void>
  /** A machine came back: every subscription it owes a window to is refetched. */
  readonly machineOnline: (machineID: string) => Effect.Effect<void>
  /** The connector restarted: its in-memory state is gone and clients must refetch. */
  readonly restart: (machineID: string) => Effect.Effect<void>
  /** The machine's own buffer dropped frames; pass its marker to the clients. */
  readonly marker: (machineID: string, frame: RemoteFrame.ResyncRequired) => Effect.Effect<void>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/control/Replay") {}

/** Reads the machine's window payload; anything else is not a window. */
export function windowOf(data: unknown): { messages: ReadonlyArray<unknown>; anchor: string | undefined } | undefined {
  if (typeof data !== "object" || data === null) return undefined
  const messages = "messages" in data ? data.messages : undefined
  if (!Array.isArray(messages)) return undefined
  const anchor = "anchor" in data ? data.anchor : undefined
  return { messages, anchor: typeof anchor === "string" ? anchor : undefined }
}

/**
 * Maps one machine answer onto what the client gets.
 *
 * A machine that cannot resolve the anchor — because the session is gone, the
 * message was pruned by a committed revert, or the connector does not serve
 * the read at all — is the one failure a client necessarily learns about: its
 * window cannot be served, so it must start over from the session rather than
 * render a transcript with a hole. Transport failures are not that: the
 * machine is simply not reachable right now, and the client already sees its
 * presence, so nothing is sent.
 */
export function plan(response: RemoteFrame.Response): Plan {
  if (response.ok) {
    const window = windowOf(response.data)
    if (window === undefined) return { kind: "skip", why: "malformed_window" }
    return { kind: "window", messages: window.messages, anchor: window.anchor }
  }
  const code = response.error.code
  if (code === "anchor_unavailable" || code === "session_not_found" || code === "unsupported")
    return { kind: "resync", reason: "anchor_unavailable" }
  return { kind: "skip", why: code }
}

export function make(options: {
  readonly clients: ClientSocket.Interface
  readonly request: Request
}): Effect.Effect<Interface, never> {
  return Effect.sync(() => {
    /** Highest `event_seq` applied per session key. */
    const applied = new Map<string, number>()

    const fetchWindow = (machineID: string, sessionID: string, anchor: string) =>
      options
        .request({
          machineID,
          method: windowMethod,
          params: { sessionID, anchor, limit: windowLimit },
        })
        .pipe(
          Effect.match({
            onSuccess: plan,
            onFailure: (error) => ({ kind: "skip", why: error.code }) satisfies Plan,
          }),
        )

    /**
     * Replays forward from an anchor, one page at a time.
     *
     * A full page means there is more behind it, so the next request continues
     * from where this one stopped. Stopping after a single page would move the
     * resumable point past messages nobody fetched and then publish the next
     * live frame as continuous — a hole in the transcript that never closes.
     */
    const forward = (
      socket: Bun.ServerWebSocket<ClientSocket.ClientData>,
      machineID: string,
      sessionID: string,
      anchor: string,
    ) =>
      Effect.gen(function* () {
        const key = ClientSocket.sessionKey(machineID, sessionID)
        let cursor: string | undefined = anchor
        for (let page = 0; page < maxPages && cursor !== undefined; page++) {
          const answer: Plan = yield* fetchWindow(machineID, sessionID, cursor)
          if (answer.kind === "skip") {
            yield* Effect.logDebug("Replay window skipped", { machine: machineID, session: sessionID, why: answer.why })
            return
          }
          if (answer.kind === "resync") {
            yield* options.clients.send(socket, {
              t: "resync_required",
              machine_id: machineID,
              session_id: sessionID,
              reason: answer.reason,
            })
            // The anchor is spent: unless the client sends a new one, there is
            // nothing left to resume from, so a later gap is not retried against it.
            yield* options.clients.setAnchor(socket, key, undefined)
            return
          }
          if (answer.messages.length > 0)
            yield* options.clients.send(socket, {
              t: "evt",
              session_id: sessionID,
              event: {
                type: "replay.window",
                messages: answer.messages,
                ...(answer.anchor === undefined ? {} : { anchor: answer.anchor }),
              },
            })
          if (answer.anchor === undefined) return
          cursor = answer.anchor
          // A short page is the end of the hole: the client holds every message
          // up to here, so this is the point it can safely resume from.
          if (answer.messages.length < windowLimit) {
            yield* options.clients.setAnchor(socket, key, cursor)
            return
          }
        }
        if (cursor === undefined) return
        // The hole is larger than we will replay in one go, so the client is
        // told to start over from the session rather than handed a truncated
        // window that would look continuous from here on.
        yield* options.clients.send(socket, {
          t: "resync_required",
          machine_id: machineID,
          session_id: sessionID,
          reason: "anchor_unavailable",
        })
        yield* options.clients.setAnchor(socket, key, undefined)
      })

    const refetch = (machineID: string, sessionID: string) =>
      Effect.gen(function* () {
        const watchers = yield* options.clients.watchers(machineID, sessionID)
        yield* Effect.forEach(
          watchers,
          (watcher) =>
            watcher.anchor === undefined
              ? Effect.void
              : forward(watcher.socket, machineID, watcher.sessionID, watcher.anchor),
          { concurrency: "unbounded" },
        )
      })

    const event: Interface["event"] = (machineID, frame) =>
      Effect.suspend(() => {
        // Momentary frames carry no sequence: ephemeral output and windows the
        // control plane itself produced fan out as they arrive.
        if (frame.session_id === undefined || frame.event_seq === undefined)
          return options.clients.publish(machineID, frame.session_id, frame).pipe(Effect.asVoid)

        const key = ClientSocket.sessionKey(machineID, frame.session_id)
        const highest = applied.get(key)
        if (highest !== undefined && frame.event_seq <= highest) return Effect.void

        if (highest !== undefined && frame.event_seq > highest + 1) {
          // A hole. The frame is not merged into the stream — the messages
          // between the client's anchor and the machine's head are fetched
          // forward, oldest first, from each client's own anchor.
          applied.set(key, frame.event_seq)
          return refetch(machineID, frame.session_id)
        }

        applied.set(key, frame.event_seq)
        return options.clients.publish(machineID, frame.session_id, frame).pipe(Effect.asVoid)
      })

    const open: Interface["open"] = (socket, frame) =>
      Effect.suspend(() =>
        frame.session_id === undefined || frame.anchor === undefined
          ? Effect.void
          : forward(socket, frame.machine_id, frame.session_id, frame.anchor),
      )

    const machineOnline: Interface["machineOnline"] = (machineID) =>
      Effect.gen(function* () {
        const watchers = yield* options.clients.watchers(machineID)
        yield* Effect.forEach(
          watchers,
          (watcher) =>
            watcher.anchor === undefined
              ? Effect.void
              : forward(watcher.socket, machineID, watcher.sessionID, watcher.anchor),
          { concurrency: "unbounded" },
        )
      })

    const restart: Interface["restart"] = (machineID) =>
      options.clients.resync(machineID, "machine_restarted").pipe(Effect.asVoid)

    const marker: Interface["marker"] = (machineID, frame) =>
      options.clients.resync(machineID, frame.reason, frame.session_id).pipe(Effect.asVoid)

    const guard = <A, E>(effect: Effect.Effect<A, E>) =>
      effect.pipe(
        Effect.catchCause((cause) => Effect.logWarning("Replay step failed", { cause })),
        Effect.asVoid,
      )

    return {
      open: (socket, frame) => guard(open(socket, frame)),
      event: (machineID, frame) => guard(event(machineID, frame)),
      machineOnline: (machineID) => guard(machineOnline(machineID)),
      restart: (machineID) => guard(restart(machineID)),
      marker: (machineID, frame) => guard(marker(machineID, frame)),
    } satisfies Interface
  })
}
