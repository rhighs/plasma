export * as Connection from "./connection.js"

import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Schema } from "effect"
import type { Anchors } from "./anchor-store.js"
import { alwaysForeground, type Adapter } from "./lifecycle.js"

/**
 * The client end of the live control-plane socket, with the TUI event stream's reconnect semantics.
 * Every subscribe frame carries its anchor, so a reconnect resumes instead of skipping work.
 * Relayed requests settle exactly once; a request whose socket dies settles `unknown` and is never re-sent.
 * The socket opener is injected, so tests supply a fake.
 */

export type Status = "connecting" | "connected" | "reconnecting"

/** One transition, kept in bounded history so a view can explain what happened. */
export interface Progress {
  readonly type: "client.connection"
  readonly created: number
  readonly data: {
    readonly status: Status | "disconnected"
    readonly attempt: number
    readonly error?: string
  }
}

export interface SocketEvent {
  readonly data?: unknown
  readonly code?: number
  readonly reason?: string
}

/** The part of a WebSocket this transport uses, so a test can supply a socket. */
export interface SocketLike {
  readonly send: (data: string) => void
  readonly close: () => void
  readonly addEventListener: (
    type: "open" | "message" | "close" | "error",
    listener: (event: SocketEvent) => void,
  ) => void
}

export interface Subscription {
  readonly machineID: string
  readonly sessionID?: string
}

/** One relayed request: a question for a named machine, carried by the control plane. */
interface RelayRequest {
  readonly machineID: string
  readonly method: string
  /**
   * The method's own parameters. The machine id travels inside this record,
   * under `machine_id`, which is where the control plane reads it before
   * relaying the rest; passing it any other way reaches a different request
   * than the one asked for.
   */
  readonly params?: Readonly<Record<string, unknown>>
  /**
   * The caller's idempotency key, carried to the machine unchanged, where it
   * decides whether a command is a duplicate. It is deliberately not the
   * correlation id: the machine dedupes by `idem`, while the request id exists
   * only to match a reply to this call and is meaningless to anyone else.
   */
  readonly idem?: string
}

/**
 * What became of a relayed request. `refused` means the outcome is known; `unknown` means nobody
 * observed the command, so the caller must read state back rather than assume either way.
 */
type RelayResult =
  | { readonly outcome: "ok"; readonly data: unknown }
  | { readonly outcome: "refused"; readonly code: string; readonly message?: string }
  | { readonly outcome: "unknown"; readonly code: string; readonly message: string }

export interface Options {
  /** Control-plane base URL; the client socket path is joined to it. */
  readonly url: string
  /** Mints a single-use ticket. Called before every attempt, reconnects included. */
  readonly ticket: () => Promise<string>
  /** Where each session resumes from. Without it a reconnect starts from the top. */
  readonly anchors?: Anchors
  /**
   * Every frame the app routes: events, presence, resync notices. Relay replies
   * are settled by `request` and do not reach this callback — a frame is not a
   * safe place to match an answer to the question that asked for it.
   */
  readonly onFrame: (frame: RemoteFrame.ToClient) => void
  /** Reports every status transition, for a view that renders connection state. */
  readonly onStatus?: (status: Status, attempt: number, error?: string) => void
  /** Classifies a ticket failure that cannot be repaired by reconnecting. */
  readonly isTerminal?: (error: unknown) => boolean
  /** Called once when `isTerminal` stops the reconnect loop. */
  readonly onTerminal?: (error: unknown) => void
  readonly lifecycle?: Adapter
  readonly open?: (url: string) => SocketLike
  /**
   * Abort and reconnect a socket that receives nothing for this long. The
   * control plane pings every heartbeat, so a quiet but healthy socket never
   * trips this; a half-open one does.
   */
  readonly idleTimeout?: number
  /**
   * A socket that has been quiet this long when the app returns to the
   * foreground is probably half-open after the device slept.
   */
  readonly foregroundIdleThreshold?: number
  /** The pause between attempts. Fixed in production; the tests shorten it. */
  readonly reconnectDelay?: number
  readonly log?: {
    readonly debug?: (message: string, data?: Readonly<Record<string, unknown>>) => void
    readonly info?: (message: string, data?: Readonly<Record<string, unknown>>) => void
  }
}

export interface Connection {
  readonly status: () => Status
  readonly attempt: () => number
  readonly error: () => string | undefined
  readonly history: () => ReadonlyArray<Progress>
  /** Subscribes to a machine (its session list) or to one session. Replayed on every reconnect. */
  readonly subscribe: (machineID: string, sessionID?: string) => void
  readonly unsubscribe: (machineID: string, sessionID?: string) => void
  /** Sends a frame — a subscription or a heartbeat. False when the socket is not up. */
  readonly send: (frame: RemoteFrame.FromClient) => boolean
  /**
   * Sends a relayed request and resolves with the machine's answer, the control
   * plane's refusal, or an explicit unknown outcome. Never rejects and never
   * re-sends: a request whose socket dies settles `unknown`, and re-sending is
   * the caller's decision because only the caller knows whether the command
   * carries an idempotency key that makes a second send safe.
   */
  readonly request: (input: RelayRequest) => Promise<RelayResult>
  readonly start: () => void
  /** Closes the socket and stays closed until `start`. Data is stale while stopped. */
  readonly stop: () => void
  /** Drops the live socket so the reconnect loop replaces it now. */
  readonly resync: (reason: string) => void
  readonly dispose: () => void
}

const connectTimeout = 2_000
const reconnectDelay = 1_000
const historyLimit = 50
export const defaultIdleTimeout = 45_000
// Longer than one server heartbeat interval: a socket silent this long when the
// app returns to the foreground is probably half-open after the device slept.
export const foregroundIdleThreshold = 20_000

/** Cap on in-flight relayed requests. The newest caller is refused, so no in-flight answer is discarded. */
export const maxPendingRequests = 64

/** Codes after which the machine may have run the command, so they settle `unknown`, not as a failure. */
const unobservedCodes: ReadonlySet<string> = new Set(["machine_gone", "timeout", "connection_lost"])

const failed = (code: string, message?: string): RelayResult =>
  unobservedCodes.has(code)
    ? { outcome: "unknown", code, message: message ?? "The outcome is unknown; read state back before retrying" }
    : { outcome: "refused", code, ...(message === undefined ? {} : { message }) }

const notConnected = (): RelayResult => ({
  outcome: "refused",
  code: "disconnected",
  message: "The client socket is not connected",
})

/** The client socket path with its single-use ticket. */
export function socketURL(baseURL: string, ticket: string): string {
  const url = new URL(RemoteFrame.clientSocketPath, baseURL.endsWith("/") ? baseURL : `${baseURL}/`)
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:"
  url.searchParams.set(RemoteFrame.ticketQuery, ticket)
  return url.toString()
}

/** The global WebSocket, narrowed to the events and fields this transport uses. */
export function openSocket(url: string): SocketLike {
  const socket = new WebSocket(url)
  return {
    send: (data) => socket.send(data),
    close: () => socket.close(),
    addEventListener: (type, listener) => {
      if (type === "message") return socket.addEventListener("message", (event) => listener({ data: event.data }))
      if (type === "close")
        return socket.addEventListener("close", (event) => listener({ code: event.code, reason: event.reason }))
      socket.addEventListener(type, () => listener({}))
    },
  }
}

const decodeFrame = Schema.decodeUnknownOption(RemoteFrame.ToClient)

/** One frame, or undefined when the socket sent something this client does not know. */
function parse(data: unknown): RemoteFrame.ToClient | undefined {
  if (typeof data !== "string") return undefined
  let value: unknown
  try {
    value = JSON.parse(data)
  } catch {
    // One bad frame is a bad frame, not a broken connection.
    return undefined
  }
  const decoded = decodeFrame(value)
  return decoded._tag === "None" ? undefined : decoded.value
}

interface Message {
  readonly type: "open" | "message" | "close" | "error"
  readonly event: SocketEvent
}

/** Turns the socket's callbacks into something awaitable, one event at a time. */
function listener(socket: SocketLike) {
  const queued: Message[] = []
  let read = 0
  let wake: (() => void) | undefined
  const push = (type: Message["type"]) => (event: SocketEvent) => {
    queued.push({ type, event })
    wake?.()
    wake = undefined
  }
  for (const type of ["open", "message", "close", "error"] as const) socket.addEventListener(type, push(type))

  return {
    next: async (): Promise<Message> => {
      while (queued.length <= read) await new Promise<void>((resolve) => (wake = resolve))
      const message = queued[read]
      read += 1
      // The queue only grows while frames are being applied; trim so a long
      // connection does not keep every frame it ever received.
      if (read > 32) {
        queued.splice(0, read)
        read = 0
      }
      return message
    },
  }
}

/** The value, or undefined once the signal aborts. */
function raced<A>(value: Promise<A>, signal: AbortSignal): Promise<A | undefined> {
  return new Promise<A | undefined>((resolve) => {
    const done = (result: A | undefined) => {
      signal.removeEventListener("abort", cancel)
      resolve(result)
    }
    const cancel = () => done(undefined)
    signal.addEventListener("abort", cancel, { once: true })
    void value.then(done)
  })
}

export function open(options: Options): Connection {
  const idleTimeout = options.idleTimeout ?? defaultIdleTimeout
  const threshold = options.foregroundIdleThreshold ?? foregroundIdleThreshold
  const delay = options.reconnectDelay ?? reconnectDelay
  const abort = new AbortController()
  const history: Progress[] = []
  const subscriptions = new Map<string, Subscription>()
  let status: Status = "connecting"
  let attempt = 0
  let failure: string | undefined
  let started = false
  let generation = 0
  let lastActivity = 0
  let forced = false
  let run: Promise<void> | undefined
  let socket: SocketLike | undefined
  let current: AbortController | undefined

  const record = (state: Progress["data"]["status"], nextAttempt: number, error?: string) => {
    history.push({
      type: "client.connection",
      created: Date.now(),
      data: { status: state, attempt: nextAttempt, error },
    })
    if (history.length > historyLimit) history.shift()
  }

  const setStatus = (next: Status, nextAttempt: number, error?: string) => {
    status = next
    attempt = nextAttempt
    failure = error
    options.onStatus?.(next, nextAttempt, error)
  }

  const send = (frame: RemoteFrame.FromClient): boolean => {
    if (socket === undefined || status !== "connected") return false
    socket.send(JSON.stringify(frame))
    return true
  }

  // Waiting callers, keyed by the correlation id this side minted. The id is
  // the client's own and the control plane restores it on the reply, so a
  // reply for one request can never settle another.
  const pending = new Map<string, (result: RelayResult) => void>()
  let correlations = 0

  const settle = (frame: RemoteFrame.Response) => {
    const answer = pending.get(frame.id)
    if (answer === undefined) {
      // A reply to a request this side no longer holds: it was already settled
      // when the socket that carried it dropped. There is no one left to tell.
      options.log?.debug?.("relay response with no pending request", { id: frame.id })
      return
    }
    pending.delete(frame.id)
    answer(frame.ok ? { outcome: "ok", data: frame.data } : failed(frame.error.code, frame.error.message))
  }

  /**
   * Every socket death passes through here — close, error, watchdog, `stop`,
   * `resync` and `dispose` all end the dial. Anything still in flight had a
   * reply that could only have arrived on the dead socket, and reconnects do
   * not re-send, so it settles `unknown`: the machine may have run it.
   */
  const abandon = () => {
    const stranded = Array.from(pending.values())
    if (stranded.length === 0) return
    pending.clear()
    for (const answer of stranded)
      answer(failed("connection_lost", "The connection dropped before the machine answered; the outcome is unknown"))
  }

  const request = (input: RelayRequest): Promise<RelayResult> =>
    new Promise((resolve) => {
      if (socket === undefined || status !== "connected") {
        resolve(notConnected())
        return
      }
      if (pending.size >= maxPendingRequests) {
        resolve({
          outcome: "refused",
          code: "too_many_pending",
          message: `At most ${maxPendingRequests} relayed requests can be in flight at once`,
        })
        return
      }
      const id = `cr_${(correlations += 1)}_${Math.random().toString(36).slice(2, 10)}`
      // Recorded before the frame is written so the entry cannot miss a reply
      // that arrives in the same tick.
      pending.set(id, resolve)
      let sent = false
      try {
        sent = send({
          t: "req",
          id,
          method: input.method,
          params: { ...(input.params ?? {}), machine_id: input.machineID },
          ...(input.idem === undefined ? {} : { idem: input.idem }),
        })
      } catch (error) {
        // A socket that throws refused the write before anything left, and a
        // caller's params can fail to serialize the same way: a known outcome,
        // but the entry must not stay pending behind it.
        pending.delete(id)
        resolve({
          outcome: "refused",
          code: "send_failed",
          message: error instanceof Error ? error.message : "The request could not be sent",
        })
        return
      }
      if (sent) return
      pending.delete(id)
      resolve(notConnected())
    })

  const key = (machineID: string, sessionID?: string) =>
    sessionID === undefined ? machineID : `${machineID}/${sessionID}`

  const subscriptionFrame = (subscription: Subscription): RemoteFrame.Subscribe => ({
    t: "sub",
    machine_id: subscription.machineID,
    session_id: subscription.sessionID,
    anchor:
      subscription.sessionID === undefined
        ? undefined
        : options.anchors?.get(subscription.machineID, subscription.sessionID),
  })

  const replay = () => {
    for (const subscription of subscriptions.values()) if (!send(subscriptionFrame(subscription))) return
  }

  const dispatch = (data: unknown) => {
    const frame = parse(data)
    if (frame === undefined) return
    // The server's heartbeat is transport plumbing: it is answered here so a
    // suspended-then-resumed client cannot be dropped for being dead.
    if (frame.t === "ping") {
      send({ t: "pong" })
      return
    }
    // A reply belongs to the request that is waiting for it, not to the frame
    // stream: handing it to `onFrame` would make every caller match responses
    // by hand, which is the bookkeeping this transport exists to own.
    if (frame.t === "res") {
      settle(frame)
      return
    }
    options.log?.debug?.("client socket frame", { type: frame.t })
    options.onFrame(frame)
  }

  /** One connection attempt. */
  async function dial(signal: AbortSignal, attempt: number): Promise<{ error?: unknown; connectedAt?: number }> {
    let connectedAt: number | undefined
    let live: SocketLike | undefined
    const dialRequest = new AbortController()
    current = dialRequest
    const cancel = () => dialRequest.abort(signal.reason)
    signal.addEventListener("abort", cancel, { once: true })
    const timeout = setTimeout(() => dialRequest.abort(new Error("Timed out connecting to server")), connectTimeout)

    // Any received frame, the server's heartbeat included, pushes the stall
    // deadline out. A timer whose deadline passed while the app was suspended
    // fires as soon as it resumes.
    let watchdog: ReturnType<typeof setTimeout> | undefined
    const touch = () => {
      lastActivity = Date.now()
      if (connectedAt === undefined) return
      clearTimeout(watchdog)
      watchdog = setTimeout(() => dialRequest.abort(new Error("Client socket stalled")), idleTimeout)
    }

    try {
      record(attempt === 0 ? "connecting" : "reconnecting", attempt)
      options.log?.info?.("client socket connecting", { attempt })
      const ticket = await options.ticket()
      if (signal.aborted) return { error: undefined, connectedAt }

      live = (options.open ?? openSocket)(socketURL(options.url, ticket))
      socket = live
      const reader = listener(live)

      const opened = await raced(reader.next(), dialRequest.signal)
      if (opened === undefined || opened.type !== "open")
        return {
          error: reasonOf(dialRequest.signal) ?? new Error("The client socket could not be opened"),
          connectedAt,
        }

      // A ticket that was accepted but never greeted is not a connection; the
      // welcome is the control plane saying the socket is usable.
      const greeted = await raced(reader.next(), dialRequest.signal)
      if (greeted === undefined) return { error: reasonOf(dialRequest.signal), connectedAt }
      if (greeted.type !== "message")
        return { error: new Error("The client socket closed before it greeted"), connectedAt }
      const frame = parse(greeted.event.data)
      if (frame === undefined || frame.t !== "welcome")
        return { error: new Error("The client socket did not start with a welcome"), connectedAt }

      clearTimeout(timeout)
      record("connected", attempt)
      connectedAt = Date.now()
      setStatus("connected", 0, undefined)
      touch()
      options.log?.info?.("client socket connected")
      options.onFrame(frame)
      replay()

      while (true) {
        const message = await raced(reader.next(), dialRequest.signal)
        if (message === undefined) return { error: reasonOf(dialRequest.signal), connectedAt }
        if (message.type === "close")
          return { error: new Error(message.event.reason || "The client socket closed"), connectedAt }
        if (message.type === "error") return { error: new Error("The client socket failed"), connectedAt }
        if (message.type !== "message") continue
        touch()
        dispatch(message.event.data)
      }
    } catch (error) {
      return { error, connectedAt }
    } finally {
      dialRequest.abort()
      if (current === dialRequest) current = undefined
      clearTimeout(timeout)
      clearTimeout(watchdog)
      signal.removeEventListener("abort", cancel)
      if (socket === live) socket = undefined
      live?.close()
      abandon()
    }
  }

  async function runStream(active: number) {
    let attempts = 0
    while (!abort.signal.aborted && started && generation === active) {
      setStatus(attempts === 0 ? "connecting" : "reconnecting", attempts, undefined)
      const controller = new AbortController()
      const cancel = () => controller.abort(abort.signal.reason)
      abort.signal.addEventListener("abort", cancel)
      const result = await dial(controller.signal, attempts)
      abort.signal.removeEventListener("abort", cancel)
      if (abort.signal.aborted || !started || generation !== active) return
      if (result.error !== undefined && options.isTerminal?.(result.error)) {
        started = false
        record("disconnected", attempts, errorMessage(result.error))
        options.onTerminal?.(result.error)
        return
      }
      if (result.connectedAt !== undefined && Date.now() - result.connectedAt >= delay) attempts = 0
      attempts += 1
      const message = errorMessage(result.error)
      record("disconnected", attempts, message)
      options.log?.info?.("client socket disconnected", { attempt: attempts, error: message })
      setStatus("reconnecting", attempts, message)
      // A deliberate resync already knows the old socket is gone; reconnect without backing off.
      if (forced) {
        forced = false
        continue
      }
      await wait(delay, controller.signal)
    }
  }

  function start() {
    if (started) return run
    started = true
    forced = false
    const active = ++generation
    const previous = run
    const task = (async () => {
      if (previous) await previous
      await runStream(active)
    })().finally(() => {
      if (run !== task) return
      run = undefined
    })
    run = task
    return run
  }

  function stop() {
    if (!started) return
    started = false
    generation += 1
    current?.abort()
    socket?.close()
    // Nothing is listening once stopped, so consumers must treat their data as
    // stale until start() reconnects.
    setStatus("connecting", 0, undefined)
  }

  // Drop the live socket so the reconnect loop replaces it now instead of
  // waiting for the idle watchdog.
  function resync(reason: string) {
    if (!started || status !== "connected") return
    options.log?.info?.("client socket resync", { reason, idle: Date.now() - lastActivity })
    forced = true
    current?.abort(new Error(reason))
  }

  const release = (options.lifecycle ?? alwaysForeground()).subscribe((state) => {
    if (state === "background") {
      // The OS suspends a backgrounded app's sockets and the network may never
      // report the hang; close deliberately and rebuild on the way back.
      stop()
      return
    }
    void start()
    // A socket that survived suspension is usually half-open. The socket itself
    // will not say so, so trust the idle clock instead.
    if (Date.now() - lastActivity >= threshold) resync("App returned to the foreground after the socket went quiet")
  })

  void start()

  return {
    status: () => status,
    attempt: () => attempt,
    error: () => failure,
    history: () => history.slice(),
    subscribe: (machineID, sessionID) => {
      const subscription = { machineID, sessionID }
      subscriptions.set(key(machineID, sessionID), subscription)
      send(subscriptionFrame(subscription))
    },
    unsubscribe: (machineID, sessionID) => {
      subscriptions.delete(key(machineID, sessionID))
      send({ t: "unsub", machine_id: machineID, session_id: sessionID })
    },
    send,
    request,
    start: () => void start(),
    stop,
    resync,
    dispose: () => {
      stop()
      abort.abort()
      release()
    },
  }
}

function reasonOf(signal: AbortSignal): Error | undefined {
  return signal.reason instanceof Error ? signal.reason : undefined
}

function errorMessage(error: unknown) {
  if (error === undefined) return undefined
  if (error instanceof Error) return error.message
  return String(error)
}

function wait(delay: number, signal: AbortSignal) {
  return new Promise<void>((resolve) => {
    const timer = setTimeout(done, delay)
    signal.addEventListener("abort", done, { once: true })
    function done() {
      clearTimeout(timer)
      signal.removeEventListener("abort", done)
      resolve()
    }
  })
}
