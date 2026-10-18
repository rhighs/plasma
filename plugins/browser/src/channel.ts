import { randomBytes } from "node:crypto"
import { type Bridge, createBridge, type ExtensionInfo, type PairingCode } from "./bridge.ts"
import { clearOwnerRecord, type OwnerRecord, readOwnerRecord, writeOwnerRecord } from "./discovery.ts"

export type ChannelStatus = {
  readonly mode: "owner" | "proxy" | "unavailable"
  readonly port: number
  readonly connected: boolean
  readonly paired: boolean
  readonly extension?: ExtensionInfo
  readonly events: readonly string[]
  readonly owner?: { readonly pid: number; readonly location?: string }
  readonly error?: string
}

export interface BrowserChannel {
  readonly mode: "owner" | "proxy" | "unavailable"
  status(): Promise<ChannelStatus>
  pair(): Promise<PairingCode>
  request<T = unknown>(method: string, params?: unknown, timeoutMs?: number): Promise<T>
  stop(): Promise<void>
}

export interface ChannelOptions {
  readonly port: number
  readonly extensionOrigin: string
  /** Owner record shared by every Supercode location on this machine. */
  readonly stateFile: string
  /** Reads the current extension token (plugin storage) whenever the owner bridge is (re)created. */
  readonly readExtensionToken?: () => Promise<string | undefined>
  readonly onToken?: (token: string) => void | Promise<void>
  readonly location?: string
  /** How long to keep trying to bind or find an owner before settling. */
  readonly resolveMs?: number
  readonly log?: (message: string) => void
}

const RESOLVE_STEP_MS = 250
const DEFAULT_RESOLVE_MS = 5_000
/** Budget for relocating the bridge when the current owner goes away. */
const RELOCATE_MS = 1_500
const PROBE_TIMEOUT_MS = 1_500
const REQUEST_TIMEOUT_MS = 15_000
/** How often a settled unavailable channel may retry before the next call fails fast. */
const UNAVAILABLE_RETRY_MS = 10_000

const describe = (error: unknown): string => (error instanceof Error ? error.message : String(error))

const isRecord = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object"

const parsePairingCode = (value: unknown): PairingCode => {
  if (!isRecord(value) || typeof value.code !== "string" || typeof value.expiresAt !== "number") {
    throw new Error("browser bridge: owner returned an invalid pairing code")
  }
  return { code: value.code, expiresAt: value.expiresAt }
}

const parseExtensionInfo = (value: unknown): ExtensionInfo | undefined => {
  if (!isRecord(value)) return
  return {
    ...(typeof value.version === "string" ? { version: value.version } : {}),
    ...(typeof value.browser === "string" ? { browser: value.browser } : {}),
    ...(Array.isArray(value.capabilities)
      ? { capabilities: value.capabilities.filter((item): item is string => typeof item === "string") }
      : {}),
  }
}

/** The current owner bridge is gone; the caller may retry after relocating. */
class OwnerUnreachable extends Error {}

type RpcOutcome =
  | { readonly kind: "result"; readonly value: unknown }
  | { readonly kind: "owner-error"; readonly message: string }
  | { readonly kind: "unreachable"; readonly message: string }

const rpc = (record: OwnerRecord, payload: unknown, timeoutMs: number): Promise<RpcOutcome> =>
  fetch(`http://127.0.0.1:${record.port}/rpc`, {
    method: "POST",
    headers: { "content-type": "application/json", authorization: `Bearer ${record.controlToken}` },
    body: JSON.stringify(payload),
    signal: AbortSignal.timeout(timeoutMs),
  }).then(
    async (response): Promise<RpcOutcome> => {
      if (response.status === 401 || response.status === 403) {
        return { kind: "unreachable", message: "browser bridge: the owner rejected this location's control token" }
      }
      if (!response.ok) {
        return { kind: "unreachable", message: `browser bridge: the owner responded ${response.status}` }
      }
      const parsed: unknown = await response.json()
      const body = isRecord(parsed) ? parsed : {}
      if (body.ok === true) return { kind: "result", value: body.result }
      return {
        kind: "owner-error",
        message: typeof body.error === "string" ? body.error : "browser bridge: owner error",
      }
    },
    (cause): RpcOutcome => ({ kind: "unreachable", message: `browser bridge: owner unreachable (${describe(cause)})` }),
  )

export async function createBrowserChannel(options: ChannelOptions): Promise<BrowserChannel> {
  const resolveMs = options.resolveMs ?? DEFAULT_RESOLVE_MS
  const controlToken = randomBytes(32).toString("hex")
  const log = options.log ?? (() => {})

  let mode: BrowserChannel["mode"] = "unavailable"
  let bridge: Bridge | undefined
  let record: OwnerRecord | undefined
  let error: string | undefined
  let recovering: Promise<boolean> | undefined
  let unavailableCheckedAt = 0

  const ownerInfo = (source: OwnerRecord) => ({
    pid: source.pid,
    ...(source.location === undefined ? {} : { location: source.location }),
  })

  const becomeOwner = async (): Promise<boolean> => {
    if (bridge) {
      mode = "owner"
      return true
    }
    const extensionToken = await options.readExtensionToken?.()
    const candidate = createBridge({
      port: options.port,
      extensionOrigin: options.extensionOrigin,
      controlToken,
      ...(extensionToken ? { token: extensionToken } : {}),
      ...(options.onToken ? { onToken: options.onToken } : {}),
      log,
    })
    try {
      await candidate.start()
    } catch (cause) {
      error = describe(cause)
      return false
    }
    bridge = candidate
    mode = "owner"
    record = undefined
    error = undefined
    await writeOwnerRecord(options.stateFile, {
      port: candidate.port,
      controlToken,
      pid: process.pid,
      ...(options.location === undefined ? {} : { location: options.location }),
      updatedAt: new Date().toISOString(),
    })
    log(`owning the bridge on 127.0.0.1:${candidate.port}`)
    return true
  }

  const adoptOwner = async (): Promise<boolean> => {
    const found = await readOwnerRecord(options.stateFile)
    if (!found || found.port !== options.port) return false
    const outcome = await rpc(found, { op: "status" }, PROBE_TIMEOUT_MS)
    if (outcome.kind !== "result") return false
    record = found
    mode = "proxy"
    error = undefined
    log(`forwarding to the bridge owned by pid ${found.pid} on 127.0.0.1:${found.port}`)
    return true
  }

  const settle = async (budgetMs: number): Promise<boolean> => {
    const deadline = Date.now() + budgetMs
    for (;;) {
      if (await becomeOwner()) return true
      if (await adoptOwner()) return true
      if (Date.now() >= deadline) return false
      await Bun.sleep(RESOLVE_STEP_MS)
    }
  }

  // One relocation at a time; a failed pass keeps the previous error in place.
  const recover = (budgetMs: number): Promise<boolean> => {
    if (recovering) return recovering
    const attempt = settle(budgetMs).finally(() => {
      recovering = undefined
    })
    recovering = attempt
    return attempt
  }

  const forwardRequest = async <T>(
    target: OwnerRecord,
    method: string,
    params: unknown,
    timeoutMs?: number,
  ): Promise<T> => {
    const outcome = await rpc(target, { op: "request", method, params }, (timeoutMs ?? REQUEST_TIMEOUT_MS) + 5_000)
    if (outcome.kind === "result") return outcome.value as T
    if (outcome.kind === "owner-error") throw new Error(outcome.message)
    throw new OwnerUnreachable(outcome.message)
  }

  const performRequest = <T>(method: string, params: unknown, timeoutMs?: number): Promise<T> => {
    if (bridge) return bridge.request<T>(method, params, timeoutMs)
    if (record) return forwardRequest<T>(record, method, params, timeoutMs)
    return Promise.reject(new OwnerUnreachable(error ?? `browser bridge: cannot listen on 127.0.0.1:${options.port}`))
  }

  const call = async <T>(run: () => Promise<T>, budgetMs: number): Promise<T> => {
    try {
      return await run()
    } catch (cause) {
      if (!(cause instanceof OwnerUnreachable)) throw cause
      if (!(await recover(budgetMs))) throw cause
      return run()
    }
  }

  const request = <T = unknown>(method: string, params?: unknown, timeoutMs?: number): Promise<T> =>
    call(() => performRequest<T>(method, params, timeoutMs), RELOCATE_MS)

  const pair = (): Promise<PairingCode> =>
    call(async () => {
      if (bridge) return bridge.pair()
      if (!record) throw new OwnerUnreachable(error ?? `browser bridge: cannot listen on 127.0.0.1:${options.port}`)
      const outcome = await rpc(record, { op: "pair" }, PROBE_TIMEOUT_MS)
      if (outcome.kind === "result") return parsePairingCode(outcome.value)
      if (outcome.kind === "owner-error") throw new Error(outcome.message)
      throw new OwnerUnreachable(outcome.message)
    }, RELOCATE_MS)

  const proxyStatus = async (target: OwnerRecord): Promise<ChannelStatus> => {
    const outcome = await rpc(target, { op: "status" }, PROBE_TIMEOUT_MS + 1_000)
    if (outcome.kind === "result") {
      const value = isRecord(outcome.value) ? outcome.value : {}
      const extension = parseExtensionInfo(value.extension)
      return {
        mode: "proxy",
        port: target.port,
        connected: value.connected === true,
        paired: value.paired === true,
        ...(extension === undefined ? {} : { extension }),
        events: Array.isArray(value.events) ? value.events.map(String) : [],
        owner: ownerInfo(target),
      }
    }
    if (outcome.kind === "owner-error") {
      return {
        mode: "proxy",
        port: target.port,
        connected: false,
        paired: false,
        events: [],
        owner: ownerInfo(target),
        error: outcome.message,
      }
    }
    throw new OwnerUnreachable(outcome.message)
  }

  const status = async (): Promise<ChannelStatus> => {
    if (bridge) {
      return {
        mode: "owner",
        port: bridge.port,
        connected: bridge.connected,
        paired: bridge.paired,
        ...(bridge.extension === undefined ? {} : { extension: bridge.extension }),
        events: bridge.events.slice(-6),
        ...(error === undefined ? {} : { error }),
      }
    }
    if (record) {
      try {
        return await proxyStatus(record)
      } catch (cause) {
        if (!(cause instanceof OwnerUnreachable)) throw cause
        if (await recover(RELOCATE_MS)) return status()
        return {
          mode: "proxy",
          port: record?.port ?? options.port,
          connected: false,
          paired: false,
          events: [],
          ...(record ? { owner: ownerInfo(record) } : {}),
          error: cause.message,
        }
      }
    }
    if (Date.now() - unavailableCheckedAt >= UNAVAILABLE_RETRY_MS) {
      unavailableCheckedAt = Date.now()
      if (await recover(RELOCATE_MS)) return status()
    }
    return {
      mode: "unavailable",
      port: options.port,
      connected: false,
      paired: false,
      events: [],
      ...(error === undefined ? {} : { error }),
    }
  }

  const stop = async () => {
    if (bridge) {
      const running = bridge
      bridge = undefined
      await clearOwnerRecord(options.stateFile, controlToken)
      await running.stop()
    }
    record = undefined
    mode = "unavailable"
  }

  await settle(resolveMs)
  if (!bridge && !record) {
    unavailableCheckedAt = Date.now()
    if (!error) error = `browser bridge: cannot listen on 127.0.0.1:${options.port}`
    log(`bridge unavailable: ${error}`)
  }

  return {
    get mode() {
      return mode
    },
    status,
    pair,
    request,
    stop,
  }
}
