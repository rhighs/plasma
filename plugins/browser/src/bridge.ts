import { createHash, randomBytes, randomInt, timingSafeEqual } from "node:crypto"

export type BridgeEvent = { readonly name: string; readonly data: unknown }

export type ExtensionInfo = {
  readonly version?: string
  readonly browser?: string
  /** Operational metadata only; capabilities never grant bridge authorization. */
  readonly capabilities?: readonly string[]
}

export type PairingCode = {
  readonly code: string
  readonly expiresAt: number
}

export interface BridgeOptions {
  readonly port: number
  readonly extensionOrigin: string
  /** Durable token; absent until the first successful pairing. */
  readonly token?: string
  /** Persists a newly issued token (plugin storage). */
  readonly onToken?: (token: string) => void | Promise<void>
  /**
   * Enables the loopback control RPC under POST /rpc with this bearer token:
   * sibling Supercode locations forward status, pairing and requests through it.
   */
  readonly controlToken?: string
  readonly onEvent?: (event: BridgeEvent) => void
  readonly authTimeoutMs?: number
  readonly requestTimeoutMs?: number
  readonly heartbeatMs?: number
  readonly staleMs?: number
  readonly now?: () => number
  readonly log?: (message: string) => void
}

export interface Bridge {
  readonly port: number
  readonly connected: boolean
  readonly paired: boolean
  readonly extension: ExtensionInfo | undefined
  /** Recent connection/auth activity, newest last (bounded). */
  readonly events: readonly string[]
  start(): Promise<void>
  stop(): Promise<void>
  /** Issues a fresh one-time pairing code, replacing any previous one. */
  pair(): PairingCode
  request<T = unknown>(method: string, params?: unknown, timeoutMs?: number): Promise<T>
}

type SocketData = {
  authed: boolean
  lastSeen: number
}

type Pending = {
  readonly resolve: (value: unknown) => void
  readonly reject: (error: Error) => void
  readonly timer: ReturnType<typeof setTimeout>
  readonly socket: Bun.ServerWebSocket<SocketData>
}

const DEFAULT_AUTH_TIMEOUT_MS = 10_000
const DEFAULT_REQUEST_TIMEOUT_MS = 15_000
const DEFAULT_HEARTBEAT_MS = 20_000
const DEFAULT_STALE_MS = 60_000
const PAIRING_TTL_MS = 300_000
/** Extension methods a sibling location may forward over the control RPC. */
const FORWARDABLE = new Set([
  "tabs.list",
  "tabs.open",
  "tabs.group",
  "page.snapshot",
  "page.pointer",
  "page.text",
  "page.navigate",
  "page.screenshot",
])

export const EXTENSION_CAPABILITIES = [
  "page.text",
  "page.navigate",
  "page.pointer.selector",
  "page.screenshot",
] as const

export const isStaleExtension = (extension: ExtensionInfo | undefined): boolean =>
  extension !== undefined && EXTENSION_CAPABILITIES.some((cap) => !extension.capabilities?.includes(cap))

const STALE_FAILURE = /unknown method|before initialization/

const requiredCapability = (method: string, params: unknown): string | undefined => {
  if (method === "page.text") return "page.text"
  if (method === "page.navigate") return "page.navigate"
  if (method === "page.screenshot") return "page.screenshot"
  if (method !== "page.pointer" || !params || typeof params !== "object") return
  if ("x" in params && typeof params.x === "number" && "y" in params && typeof params.y === "number") return
  if ("ref" in params && typeof params.ref === "string") return
  if ("selector" in params && typeof params.selector === "string") return "page.pointer.selector"
}

const staleExtensionError = (capability: string, extension: ExtensionInfo | undefined): Error => {
  const version = extension?.version ? ` (${extension.version})` : ""
  return new Error(
    `browser bridge: loaded unpacked extension${version} is stale or did not finish its capability handshake; reload Supercode Browser Bridge from plugins/browser/extension, then reconnect (missing ${capability})`,
  )
}

const digest = (value: string): Buffer => createHash("sha256").update(value).digest()

/** Constant-time comparison over equal-length digests. */
function sameSecret(a: string, b: string): boolean {
  return timingSafeEqual(digest(a), digest(b))
}

const describe = (error: unknown): string => (error instanceof Error ? error.message : String(error))

const isRecord = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object"

export function createBridge(options: BridgeOptions): Bridge {
  const now = options.now ?? (() => Date.now())
  const authTimeoutMs = options.authTimeoutMs ?? DEFAULT_AUTH_TIMEOUT_MS
  const requestTimeoutMs = options.requestTimeoutMs ?? DEFAULT_REQUEST_TIMEOUT_MS
  const heartbeatMs = options.heartbeatMs ?? DEFAULT_HEARTBEAT_MS
  const staleMs = options.staleMs ?? DEFAULT_STALE_MS
  const log = options.log ?? (() => {})

  let token = options.token
  let server: Bun.Server<SocketData> | undefined
  let heartbeat: ReturnType<typeof setInterval> | undefined
  let pairing: PairingCode | undefined
  let extension: ExtensionInfo | undefined
  let authedSocket: Bun.ServerWebSocket<SocketData> | undefined
  const pending = new Map<string, Pending>()
  const events: string[] = []
  let sequence = 0

  const record = (message: string) => {
    events.push(`${new Date().toISOString().slice(11, 19)} ${message}`)
    if (events.length > 12) events.splice(0, events.length - 12)
    log(message)
  }

  const send = (socket: Bun.ServerWebSocket<SocketData>, payload: unknown) => {
    try {
      socket.send(JSON.stringify(payload))
    } catch {
      // A send can race with socket teardown; dropping the payload is safe.
    }
  }

  const failPending = (error: Error) => {
    for (const [id, entry] of pending) {
      clearTimeout(entry.timer)
      entry.reject(error)
      pending.delete(id)
    }
  }

  const failSocketPending = (socket: Bun.ServerWebSocket<SocketData>, error: Error) => {
    for (const [id, entry] of pending) {
      if (entry.socket !== socket) continue
      clearTimeout(entry.timer)
      entry.reject(error)
      pending.delete(id)
    }
  }

  const closeUnauthenticated = (socket: Bun.ServerWebSocket<SocketData>, reason: string) => {
    record(`rejected: ${reason}`)
    send(socket, { t: "auth-fail", reason })
    try {
      socket.close(1008, reason)
    } catch {
      // WebSocket teardown can race with close; no recovery is needed.
    }
  }

  const acceptSocket = (socket: Bun.ServerWebSocket<SocketData>) => {
    const previous = authedSocket
    socket.data.authed = true
    authedSocket = socket
    if (previous && previous !== socket) {
      extension = undefined
      failSocketPending(previous, new Error("browser bridge: extension connection replaced"))
      try {
        previous.close(1001, "replaced by a new connection")
      } catch {
        // WebSocket teardown can race with close; no recovery is needed.
      }
    }
  }

  const handlePair = async (socket: Bun.ServerWebSocket<SocketData>, code: string) => {
    const active = pairing
    if (!active || now() > active.expiresAt || !sameSecret(code.trim(), active.code)) {
      closeUnauthenticated(socket, "invalid or expired pairing code")
      return
    }
    pairing = undefined
    if (!token) {
      token = randomBytes(32).toString("hex")
      await options.onToken?.(token)
    }
    acceptSocket(socket)
    send(socket, { t: "pair-ok", token })
    record("extension paired")
  }

  const handleAuth = (socket: Bun.ServerWebSocket<SocketData>, candidate: string) => {
    if (!token || !sameSecret(candidate, token)) {
      closeUnauthenticated(socket, "invalid token")
      return
    }
    acceptSocket(socket)
    send(socket, { t: "auth-ok" })
    record("extension authenticated")
  }

  const handleMessage = (socket: Bun.ServerWebSocket<SocketData>, raw: string | Buffer) => {
    socket.data.lastSeen = now()
    let message: Record<string, unknown>
    try {
      const parsed: unknown = JSON.parse(typeof raw === "string" ? raw : raw.toString())
      if (!isRecord(parsed)) return
      message = parsed
    } catch {
      return
    }

    if (!socket.data.authed) {
      if (message.t === "auth" && typeof message.token === "string") {
        handleAuth(socket, message.token)
        return
      }
      if (message.t === "pair" && typeof message.code === "string") {
        void handlePair(socket, message.code)
        return
      }
      closeUnauthenticated(socket, "authentication required")
      return
    }

    if (socket !== authedSocket) return

    switch (message.t) {
      case "hello":
        extension = {
          ...(typeof message.version === "string" ? { version: message.version } : {}),
          ...(typeof message.browser === "string" ? { browser: message.browser } : {}),
          ...(Array.isArray(message.capabilities)
            ? { capabilities: message.capabilities.filter((item) => typeof item === "string") }
            : {}),
        }
        return
      case "ping":
        send(socket, { t: "pong" })
        return
      case "pong":
        return
      case "event":
        if (typeof message.name === "string") options.onEvent?.({ name: message.name, data: message.data })
        return
      case "res": {
        const id = String(message.id)
        const entry = pending.get(id)
        if (!entry) return
        pending.delete(id)
        clearTimeout(entry.timer)
        if (message.ok) {
          entry.resolve(message.result)
          return
        }
        const failure = typeof message.error === "string" ? message.error : "browser bridge: extension error"
        entry.reject(
          new Error(
            STALE_FAILURE.test(failure)
              ? `${failure}; the loaded extension build looks stale, reload Supercode Browser Bridge at chrome://extensions`
              : failure,
          ),
        )
        return
      }
      default:
        return
    }
  }

  const issuePairing = (): PairingCode => {
    const code = String(randomInt(0, 1_000_000)).padStart(6, "0")
    pairing = { code, expiresAt: now() + PAIRING_TTL_MS }
    return pairing
  }

  const dispatch = <T>(method: string, params?: unknown, timeoutMs?: number): Promise<T> => {
    const socket = authedSocket
    if (!socket) return Promise.reject(new Error("browser bridge: extension not connected"))
    const capability = requiredCapability(method, params)
    if (capability && !extension?.capabilities?.includes(capability)) {
      return Promise.reject(staleExtensionError(capability, extension))
    }
    const id = `r${++sequence}`
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => {
        pending.delete(id)
        reject(new Error(`browser bridge: ${method} timed out`))
      }, timeoutMs ?? requestTimeoutMs)
      pending.set(id, { resolve: resolve as (value: unknown) => void, reject, timer, socket })
      send(socket, { t: "req", id, method, params })
    })
  }

  const json = (payload: unknown, status = 200) => Response.json(payload, { status })

  const handleControl = async (request: Request): Promise<Response> => {
    const controlToken = options.controlToken
    if (!controlToken) return new Response("not found", { status: 404 })
    if (request.method !== "POST") return json({ ok: false, error: "method not allowed" }, 405)
    const header = request.headers.get("authorization") ?? ""
    const presented = header.startsWith("Bearer ") ? header.slice(7) : ""
    if (!presented || !sameSecret(presented, controlToken)) return json({ ok: false, error: "unauthorized" }, 401)
    if (!(request.headers.get("content-type") ?? "").startsWith("application/json")) {
      return json({ ok: false, error: "unsupported media type" }, 415)
    }

    let body: Record<string, unknown>
    try {
      const parsed: unknown = await request.json()
      if (!isRecord(parsed)) return json({ ok: false, error: "bad request" }, 400)
      body = parsed
    } catch {
      return json({ ok: false, error: "bad request" }, 400)
    }

    if (body.op === "status") {
      return json({
        ok: true,
        result: {
          port: server?.port ?? options.port,
          connected: authedSocket !== undefined,
          paired: token !== undefined,
          ...(extension === undefined ? {} : { extension }),
          events: events.slice(-6),
        },
      })
    }

    if (body.op === "pair") return json({ ok: true, result: issuePairing() })

    if (body.op === "request") {
      const method = typeof body.method === "string" ? body.method : ""
      if (!FORWARDABLE.has(method)) return json({ ok: false, error: `method not allowed: ${method}` }, 400)
      try {
        return json({ ok: true, result: await dispatch(method, body.params) })
      } catch (error) {
        return json({ ok: false, error: describe(error) })
      }
    }

    return json({ ok: false, error: "unknown op" }, 400)
  }

  return {
    get port() {
      return server?.port ?? options.port
    },
    get connected() {
      return authedSocket !== undefined
    },
    get paired() {
      return token !== undefined
    },
    get extension() {
      return extension
    },
    get events() {
      return [...events]
    },

    async start() {
      if (server) return
      try {
        server = Bun.serve<SocketData>({
          hostname: "127.0.0.1",
          port: options.port,
          fetch(request, srv) {
            const url = new URL(request.url)
            if (url.pathname === "/rpc") return handleControl(request)
            if (url.pathname !== "/ws") return new Response("not found", { status: 404 })
            const origin = request.headers.get("origin") ?? ""
            if (origin !== options.extensionOrigin) return new Response("forbidden", { status: 403 })
            if (srv.upgrade(request, { data: { authed: false, lastSeen: now() } })) return undefined
            return new Response("upgrade failed", { status: 400 })
          },
          websocket: {
            open(socket) {
              record("extension socket opened")
              setTimeout(() => {
                if (!socket.data.authed) closeUnauthenticated(socket, "authentication timeout")
              }, authTimeoutMs)
            },
            message: handleMessage,
            close(socket) {
              record("extension socket closed")
              if (socket !== authedSocket) return
              authedSocket = undefined
              extension = undefined
              failPending(new Error("browser bridge: extension disconnected"))
            },
          },
        })
      } catch (error) {
        throw new Error(`browser bridge: cannot listen on 127.0.0.1:${options.port} (${describe(error)})`)
      }
      heartbeat = setInterval(() => {
        const socket = authedSocket
        if (!socket) return
        if (now() - socket.data.lastSeen > staleMs) {
          try {
            socket.close(1001, "stale")
          } catch {
            // WebSocket teardown can race with close; no recovery is needed.
          }
          return
        }
        send(socket, { t: "ping" })
      }, heartbeatMs)
      heartbeat.unref?.()
      log(`listening on 127.0.0.1:${server.port}`)
    },

    async stop() {
      if (heartbeat) {
        clearInterval(heartbeat)
        heartbeat = undefined
      }
      failPending(new Error("browser bridge: stopped"))
      const socket = authedSocket
      authedSocket = undefined
      extension = undefined
      if (socket) {
        try {
          socket.close(1001, "bridge stopped")
        } catch {
          // WebSocket teardown can race with close; no recovery is needed.
        }
      }
      const running = server
      server = undefined
      if (running) await running.stop(true)
    },

    pair: issuePairing,
    request: dispatch,
  }
}
