import { ControlConfig } from "@supercode/control/config"
import { Database, DbError } from "@supercode/control/db"
import { Google } from "@supercode/control/google"
import { makeAppLayer, serve } from "@supercode/control/server"
import { Identity } from "@supercode/remote/identity"
import { Link } from "@supercode/remote/link"
import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Effect, Fiber } from "effect"
import { generateKeyPairSync } from "node:crypto"

/**
 * The fixtures the security tests share: a real control plane on an ephemeral
 * port, real accounts over HTTP, a real machine link driven by a scripted
 * machine, and real client sockets.
 *
 * Nothing here stubs the thing under test. The tenancy matrix, the metadata
 * policy and the audit rows are all asserted through the same HTTP and socket
 * surfaces a deployed control plane serves.
 *
 * These fixtures are deliberately additive: they never truncate, and every
 * account, machine and rate-limit subject they create is unique, so a file
 * that runs them cannot erase another file's rows.
 */
export const databaseUrl = process.env.CONTROL_TEST_DATABASE_URL

export const settings: ControlConfig.Info = {
  databaseUrl: databaseUrl ?? "",
  publicBaseUrl: "https://remote.test",
  sessionSecret: "test-secret-that-is-long-enough-for-the-check",
  hostname: "127.0.0.1",
  port: 0,
  pairingTtlSeconds: 600,
  accessTokenTtlSeconds: 900,
  refreshTokenTtlDays: 30,
}

/** A unique subject for this process, so fixtures never collide across files. */
export const unique = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`

export const accountEmail = (label: string) => `${label}-${unique}@example.test`

export interface Harness {
  readonly base: string
  readonly stop: () => Promise<void>
}

export interface ControlPlaneOptions {
  /**
   * Enables Google sign-in for this harness. The verifier is injected so no
   * flow test leaves the process; the real verifier is covered on its own.
   */
  readonly google?: {
    readonly verify: Google.Verifier
    readonly allowedDomains?: ReadonlyArray<string>
    readonly flowTtlSeconds?: number
    readonly appRedirectURI?: string
  }
}

/**
 * Boots one control plane for the lifetime of a test file. Migrations and
 * readiness are complete before the promise resolves: `serve` sets the URL
 * only after it binds, and it binds only after migrating.
 */
export const startControlPlane = async (options: ControlPlaneOptions = {}): Promise<Harness> => {
  const google: ControlConfig.GoogleConfig | undefined =
    options.google === undefined
      ? undefined
      : {
          clientID: "test-google-client",
          clientSecret: "test-google-secret",
          allowedDomains: options.google.allowedDomains ?? ["example.test"],
          flowTtlSeconds: options.google.flowTtlSeconds ?? 600,
          appRedirectURI: options.google.appRedirectURI ?? "supercode://remote/google",
          callbackURI: `${settings.publicBaseUrl}/api/remote/account/google/callback`,
        }
  const configured = { ...settings, ...(google === undefined ? {} : { google }) }
  let base = ""
  const program = Effect.gen(function* () {
    yield* serve(configured, (url) => Effect.sync(() => void (base = url)))
  }) as Effect.Effect<void, DbError>
  const fiber = Effect.runFork(
    program.pipe(Effect.provide(makeAppLayer(configured, { googleVerify: options.google?.verify })), Effect.scoped),
  )
  const deadline = Date.now() + 10_000
  while (base === "" && Date.now() < deadline) await Bun.sleep(25)
  if (base === "") {
    await Effect.runPromise(Fiber.interrupt(fiber))
    throw new Error("the control plane did not bind")
  }
  return { base, stop: () => Effect.runPromise(Fiber.interrupt(fiber).pipe(Effect.asVoid)) }
}

/** Runs one program against the control plane's services and the test database. */
export const withDatabase = <A>(use: (db: Database.Interface) => Promise<A>): Promise<A> =>
  Effect.runPromise(
    Effect.gen(function* () {
      const db = yield* Database.Service
      return yield* Effect.promise(() => use(db))
    }).pipe(Effect.provide(makeAppLayer(settings))),
  )

export interface HttpResult<A> {
  readonly status: number
  readonly body: A
}

const url = (base: string, path: string) => new URL(path.replace(/^\//, ""), base.endsWith("/") ? base : `${base}/`)

export const request = async <A>(
  base: string,
  path: string,
  init: RequestInit & { readonly access?: string } = {},
): Promise<HttpResult<A>> => {
  const { access, ...rest } = init
  const response = await fetch(url(base, path), {
    ...rest,
    headers: {
      "content-type": "application/json",
      ...(access === undefined ? {} : { authorization: `Bearer ${access}` }),
      ...(rest.headers ?? {}),
    },
  })
  const text = await response.text()
  const body = (text === "" ? undefined : JSON.parse(text)) as A
  return { status: response.status, body }
}

export interface Account {
  readonly id: string
  readonly email: string
  readonly access: string
}

export const register = async (base: string, label: string, password = "correct horse battery"): Promise<Account> => {
  const email = accountEmail(label)
  const { status, body } = await request<{ account: { id: string }; tokens: { access: string } }>(
    base,
    "/api/remote/account",
    { method: "POST", body: JSON.stringify({ email, password }) },
  )
  if (status !== 200) throw new Error(`register failed (${status}): ${JSON.stringify(body)}`)
  return { id: body.account.id, email, access: body.tokens.access }
}

/** An Ed25519 identity that lives in memory; the connector's Keychain path is not what is under test. */
export const machineKey = (): Identity.MachineKey => {
  const pair = generateKeyPairSync("ed25519")
  return {
    publicKey: pair.publicKey.export({ format: "der", type: "spki" }).toString("base64url"),
    privateKey: pair.privateKey.export({ format: "der", type: "pkcs8" }).toString("base64url"),
    algorithm: "ed25519",
    created: Date.now(),
  }
}

export interface RelayedRequest {
  readonly method: string
  readonly params: Readonly<Record<string, unknown>>
}

export interface MachineFixture {
  readonly machineID: string
  readonly key: Identity.MachineKey
  /** Every request the control plane actually forwarded, in arrival order. */
  readonly requests: ReadonlyArray<RelayedRequest>
  readonly connected: () => boolean
  /** The close code the connector observed, once the link ends. */
  readonly closeCode: () => number | undefined
  readonly stop: () => Promise<void>
}

/**
 * Runs a machine through the real pairing ceremony, then connects it with the
 * real link and a scripted request handler. The scripted machine echoes every
 * forwarded request, which is what lets a test assert that a refused request
 * never reached it.
 */
export const pairMachine = async (
  base: string,
  input: {
    readonly access: string
    readonly name: string
    readonly snapshot?: Effect.Effect<Link.Snapshot>
    readonly answer?: (request: RelayedRequest) => void
  },
): Promise<MachineFixture> => {
  const key = machineKey()
  const started = await request<{ device_code: string; user_code: string }>(base, "/api/remote/pairing", {
    method: "POST",
    body: JSON.stringify({ public_key: key.publicKey, algorithm: "ed25519", machine_name: input.name }),
  })
  if (started.status !== 200) throw new Error(`pairing.start failed (${started.status})`)
  const approved = await request(base, "/api/remote/pairing/approve", {
    method: "POST",
    access: input.access,
    body: JSON.stringify({ user_code: started.body.user_code, approve: true }),
  })
  if (approved.status !== 200) throw new Error(`pairing.approve failed (${approved.status})`)
  const polled = await request<
    | {
        status: string
        enrollment: { machine_id: string; name: string; server_public_key: string; generation: number }
      }
    | { status: string }
  >(base, "/api/remote/pairing/poll", {
    method: "POST",
    body: JSON.stringify({ device_code: started.body.device_code }),
  })
  if (polled.status !== 200 || polled.body.status !== "approved") throw new Error("pairing did not complete")
  const enrollment = (
    polled.body as { enrollment: { machine_id: string; name: string; server_public_key: string; generation: number } }
  ).enrollment

  const requests: RelayedRequest[] = []
  const state = { connected: false, closeCode: undefined as number | undefined }
  const fiber = Effect.runFork(
    Effect.scoped(
      Link.run({
        serverURL: base,
        key,
        enrollment: {
          machineID: enrollment.machine_id,
          name: enrollment.name,
          serverURL: base,
          serverPublicKey: enrollment.server_public_key,
          generation: enrollment.generation,
          paired: Date.now(),
        },
        ...(input.snapshot === undefined ? {} : { snapshot: () => input.snapshot! }),
        handlers: {
          onRequest: (frame) =>
            Effect.sync(() => {
              const relayed: RelayedRequest = { method: frame.method, params: frame.params }
              requests.push(relayed)
              input.answer?.(relayed)
              return {
                t: "res" as const,
                id: frame.id,
                ok: true as const,
                data: { echoed: frame.method, params: frame.params },
              }
            }),
        },
        onConnected: () => Effect.sync(() => void (state.connected = true)),
        onDisconnected: (close) => Effect.sync(() => void (state.closeCode = close.code)),
      }),
    ),
  )

  const deadline = Date.now() + 10_000
  while (!state.connected && Date.now() < deadline) await Bun.sleep(25)
  if (!state.connected) {
    await Effect.runPromise(Fiber.interrupt(fiber))
    throw new Error("the machine link did not connect")
  }

  return {
    machineID: enrollment.machine_id,
    key,
    requests,
    connected: () => state.connected,
    closeCode: () => state.closeCode,
    stop: () => Effect.runPromise(Fiber.interrupt(fiber).pipe(Effect.asVoid)),
  }
}

/** Flips the per-machine content policy the way an account setting would. */
export const setMetadataOnly = (machineID: string, value: boolean) =>
  withDatabase(async (db) => {
    await db.sql`UPDATE machine SET metadata_only = ${value} WHERE id = ${machineID}`
  })

export interface ClientFrame {
  readonly t: string
  readonly id?: string
  readonly ok?: boolean
  readonly data?: unknown
  readonly error?: { readonly code?: string; readonly message?: string }
  readonly status?: string
  readonly reason?: string
  readonly machine_id?: string
  readonly session_id?: string
  readonly event?: unknown
}

export interface ClientFixture {
  readonly frames: ReadonlyArray<ClientFrame>
  readonly closed: () => { readonly code: number; readonly reason: string } | undefined
  readonly send: (frame: unknown) => void
  readonly waitFor: (predicate: (frame: ClientFrame) => boolean, timeoutMs?: number) => Promise<ClientFrame>
  readonly settle: (millis?: number) => Promise<void>
  readonly close: () => void
}

/** Opens a real client socket with a real single-use ticket. */
export const openClient = async (base: string, access: string): Promise<ClientFixture> => {
  const ticketed = await request<{ ticket: string }>(base, "/api/remote/client/ticket", {
    method: "POST",
    access,
    body: JSON.stringify({ label: "security test" }),
  })
  if (ticketed.status !== 200) throw new Error(`client.ticket failed (${ticketed.status})`)
  const socketURL = new URL(RemoteFrame.clientSocketPath, base)
  socketURL.protocol = socketURL.protocol === "https:" ? "wss:" : "ws:"
  socketURL.searchParams.set(RemoteFrame.ticketQuery, ticketed.body.ticket)

  return new Promise((resolve, reject) => {
    const frames: ClientFrame[] = []
    let closed: { code: number; reason: string } | undefined
    const socket = new WebSocket(socketURL)
    socket.addEventListener("message", (event) => {
      const frame = JSON.parse(String(event.data)) as ClientFrame
      frames.push(frame)
      if (frame.t === "ping") socket.send(JSON.stringify({ t: "pong" }))
    })
    socket.addEventListener(
      "close",
      (event) => void (closed = { code: event.code, reason: event.reason === "" ? "" : String(event.reason) }),
    )
    socket.addEventListener("error", () => reject(new Error("the client socket did not open")))
    socket.addEventListener("open", () =>
      resolve({
        frames,
        closed: () => closed,
        send: (frame) => socket.send(JSON.stringify(frame)),
        waitFor: async (predicate, timeoutMs = 8_000) => {
          const deadline = Date.now() + timeoutMs
          while (Date.now() < deadline) {
            const found = frames.find(predicate)
            if (found !== undefined) return found
            await Bun.sleep(20)
          }
          throw new Error(`timed out waiting for a frame; saw ${JSON.stringify(frames.map((frame) => frame.t))}`)
        },
        settle: (millis = 150) => Bun.sleep(millis),
        close: () => socket.close(),
      }),
    )
  })
}
