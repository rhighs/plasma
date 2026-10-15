export * as Connection from "./connection.js"

import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Schema } from "effect"
import type { Anchors } from "./anchor-store.js"
import { alwaysForeground, type Adapter } from "./lifecycle.js"

/**
 * The client end of the live control-plane socket, with the reconnect semantics
 * of the TUI's event stream: the same status vocabulary, the same idle
 * watchdog, and the same foreground threshold for the socket that went
 * half-open while the device slept.
 *
 * The difference is what a reconnect has to re-establish. A dropped event
 * stream can be resumed by refetching state; a dropped subscription has to say
 * where the client got to, or the transcript silently skips work. So every
 * subscribe frame carries the anchor from the anchor store, and every
 * (re)connect replays the subscriptions with the anchor they hold now.
 *
 * The socket opener is injected: the default is the global `WebSocket`, which
 * both browsers and React Native have, and tests supply a fake.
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

export interface Options {
  /** Control-plane base URL; the client socket path is joined to it. */
  readonly url: string
  /** Mints a single-use ticket. Called before every attempt, reconnects included. */
  readonly ticket: () => Promise<string>
  /** Where each session resumes from. Without it a reconnect starts from the top. */
  readonly anchors?: Anchors
  readonly onFrame: (frame: RemoteFrame.ToClient) => void
  /** Reports every status transition, for a view that renders connection state. */
  readonly onStatus?: (status: Status, attempt: number, error?: string) => void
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
  /** Sends a frame — a relayed request, mostly. False when the socket is not up. */
  readonly send: (frame: RemoteFrame.FromClient) => boolean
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
    history.push({ type: "client.connection", created: Date.now(), data: { status: state, attempt: nextAttempt, error } })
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

  const key = (machineID: string, sessionID?: string) => (sessionID === undefined ? machineID : `${machineID}/${sessionID}`)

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
    options.log?.debug?.("client socket frame", { type: frame.t })
    options.onFrame(frame)
  }

  /** One connection attempt. */
  async function dial(signal: AbortSignal, attempt: number): Promise<{ error?: unknown; connectedAt?: number }> {
    let connectedAt: number | undefined
    let live: SocketLike | undefined
    const request = new AbortController()
    current = request
    const cancel = () => request.abort(signal.reason)
    signal.addEventListener("abort", cancel, { once: true })
    const timeout = setTimeout(() => request.abort(new Error("Timed out connecting to server")), connectTimeout)

    // Any received frame, the server's heartbeat included, pushes the stall
    // deadline out. A timer whose deadline passed while the app was suspended
    // fires as soon as it resumes.
    let watchdog: ReturnType<typeof setTimeout> | undefined
    const touch = () => {
      lastActivity = Date.now()
      if (connectedAt === undefined) return
      clearTimeout(watchdog)
      watchdog = setTimeout(() => request.abort(new Error("Client socket stalled")), idleTimeout)
    }

    try {
      record(attempt === 0 ? "connecting" : "reconnecting", attempt)
      options.log?.info?.("client socket connecting", { attempt })
      const ticket = await options.ticket()
      if (signal.aborted) return { error: undefined, connectedAt }

      live = (options.open ?? openSocket)(socketURL(options.url, ticket))
      socket = live
      const reader = listener(live)

      const opened = await raced(reader.next(), request.signal)
      if (opened === undefined || opened.type !== "open")
        return { error: reasonOf(request.signal) ?? new Error("The client socket could not be opened"), connectedAt }

      // A ticket that was accepted but never greeted is not a connection; the
      // welcome is the control plane saying the socket is usable.
      const greeted = await raced(reader.next(), request.signal)
      if (greeted === undefined) return { error: reasonOf(request.signal), connectedAt }
      if (greeted.type !== "message") return { error: new Error("The client socket closed before it greeted"), connectedAt }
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
        const message = await raced(reader.next(), request.signal)
        if (message === undefined) return { error: reasonOf(request.signal), connectedAt }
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
      request.abort()
      if (current === request) current = undefined
      clearTimeout(timeout)
      clearTimeout(watchdog)
      signal.removeEventListener("abort", cancel)
      if (socket === live) socket = undefined
      live?.close()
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
