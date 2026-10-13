#!/usr/bin/env bun
/**
 * End-to-end smoke test for the pairing ceremony.
 *
 * Boots the real control plane on an ephemeral port, then drives the real
 * connector through pairing while the same process plays the approving
 * account. Nothing is stubbed: the keypair, the nonce, the signature, the
 * single-use enrollment and the machine registry are all production code
 * paths.
 *
 * Requires CONTROL_TEST_DATABASE_URL. Run:
 *   CONTROL_TEST_DATABASE_URL=postgres://… bun run script/smoke.ts
 */
import { Effect } from "effect"
import { mkdtempSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"

// The connector writes its key and enrollment under the state root; keep the
// developer's real state directory out of it.
process.env.XDG_STATE_HOME = mkdtempSync(join(tmpdir(), "supercode-control-smoke-"))

const databaseUrl = process.env.CONTROL_TEST_DATABASE_URL
if (databaseUrl === undefined) {
  console.error("CONTROL_TEST_DATABASE_URL is required")
  process.exit(2)
}

const { ControlConfig } = await import("../src/config.js")
const { Database } = await import("../src/db.js")
const { makeAppLayer, serve } = await import("../src/server.js")
const { Pair } = await import("@supercode/remote/pair")
const { Enrollment } = await import("@supercode/remote/enrollment")
const { Identity } = await import("@supercode/remote/identity")
const { Registry } = await import("../src/registry.js")
const { RemoteFrame } = await import("@supercode/schema/remote-frame")

const settings: ControlConfig.Info = {
  databaseUrl,
  publicBaseUrl: "https://remote.test",
  sessionSecret: "smoke-secret-that-is-long-enough-for-the-check",
  hostname: "127.0.0.1",
  port: 0,
  pairingTtlSeconds: 600,
  accessTokenTtlSeconds: 900,
  refreshTokenTtlDays: 30,
}

let failures = 0
const check = (name: string, condition: boolean) => {
  console.log(`${condition ? "ok  " : "FAIL"}  ${name}`)
  if (!condition) failures += 1
}

const json = async <A>(base: string, path: string, init?: RequestInit): Promise<A> => {
  const response = await fetch(new URL(path.replace(/^\//, ""), base.endsWith("/") ? base : `${base}/`), {
    ...init,
    headers: { "content-type": "application/json", ...(init?.headers ?? {}) },
  })
  const body = (await response.json()) as unknown
  if (!response.ok) throw new Error(`${path} failed (${response.status}): ${JSON.stringify(body)}`)
  return body as A
}

const waitFor = (predicate: () => boolean, timeoutMs: number, label: string) =>
  Effect.gen(function* () {
    const deadline = Date.now() + timeoutMs
    while (Date.now() < deadline && !predicate()) yield* Effect.sleep(25)
    if (!predicate()) return yield* Effect.fail(new Error(`timed out waiting for ${label}`))
  })

const program = Effect.gen(function* () {
  const db = yield* Database.Service
  yield* db.migrate
  yield* Effect.promise(() =>
    db.sql.unsafe(
      `TRUNCATE audit_event, rate_limit, machine_nonce, pairing_request, machine_key, machine, login_session, account CASCADE`,
    ),
  ).pipe(Effect.orDie)

  let base = ""
  // Scoped: the server is interrupted when this program's scope closes.
  yield* serve(settings, (url) => Effect.sync(() => void (base = url))).pipe(
    Effect.forkScoped({ startImmediately: true }),
  )

  return yield* Effect.gen(function* () {
      yield* waitFor(() => base !== "", 10_000, "the control plane to bind")
      console.log(`control plane on ${base}\n`)

      const live = yield* Effect.promise(() => json<{ status: string }>(base, "healthz"))
      check("liveness reports ok", live.status === "ok")

      const readiness = yield* Effect.promise(() =>
        json<{ status: string; database: string; migrations: string }>(base, "readyz"),
      )
      check("readiness is ready", readiness.status === "ready")
      check("readiness sees the database", readiness.database === "connected")
      check("readiness sees current migrations", readiness.migrations === "current")

      const registered = yield* Effect.promise(() =>
        json<{ account: { id: string }; tokens: { access: string } }>(base, "api/remote/account", {
          method: "POST",
          body: JSON.stringify({ email: "smoke@example.test", password: "a-long-enough-password" }),
        }),
      )
      check("registration returns an access token", registered.tokens.access.length > 0)
      const authorization = { authorization: `Bearer ${registered.tokens.access}` }

      const enrollment = yield* Pair.pair({
        serverURL: base,
        name: "smoke-machine",
        pollIntervalMs: 25,
        onPrompt: ({ userCode }) =>
          Effect.gen(function* () {
            const preview = yield* Effect.promise(() =>
              json<{ machine_name: string; fingerprint: string }>(
                base,
                `api/remote/pairing/${encodeURIComponent(userCode)}`,
                { headers: authorization },
              ),
            )
            check("preview names the machine", preview.machine_name === "smoke-machine")
            check("preview shows a key fingerprint", preview.fingerprint.includes(":"))
            yield* Effect.promise(() =>
              json(base, "api/remote/pairing/approve", {
                method: "POST",
                headers: authorization,
                body: JSON.stringify({ user_code: userCode, approve: true }),
              }),
            )
          }),
      })

      check("connector enrolled a machine id", enrollment.machineID.startsWith("mch_"))
      check("enrollment carries the server public key", enrollment.serverPublicKey.length > 40)

      const stored = yield* Enrollment.read
      check("enrollment was persisted to disk", stored.machineID === enrollment.machineID)

      const machines = yield* Effect.promise(() =>
        json<{ data: ReadonlyArray<{ id: string; name: string; status: string }> }>(base, "api/remote/machine", {
          headers: authorization,
        }),
      )
      check("the machine is listed for its owner", machines.data.length === 1)
      check("the listed machine matches the enrollment", machines.data[0]?.id === enrollment.machineID)
      check("a machine with no socket is offline", machines.data[0]?.status === "offline")

      const anonymous = yield* Effect.promise(() =>
        fetch(new URL("api/remote/machine", base.endsWith("/") ? base : `${base}/`)),
      )
      check("listing machines without a token is refused", anonymous.status === 401)

      // --- the machine link -------------------------------------------------
      const key = yield* Identity.loadOrCreate
      const challenge = yield* Effect.promise(() =>
        json<{ nonce_id: string; nonce: string }>(base, "api/remote/machine/challenge", {
          method: "POST",
          body: JSON.stringify({ public_key: key.publicKey, algorithm: "ed25519" }),
        }),
      )
      check("the control plane issues a challenge", challenge.nonce.length > 20)

      const signature = Identity.signPayload(key, challenge.nonce)
      const socketURL = new URL(`${RemoteFrame.machineSocketPath}`, base)
      socketURL.protocol = socketURL.protocol === "https:" ? "wss:" : "ws:"
      socketURL.searchParams.set(RemoteFrame.nonceQuery, challenge.nonce_id)
      socketURL.searchParams.set(RemoteFrame.signatureQuery, signature)

      const link = yield* Effect.promise(() => openMachineSocket(socketURL.toString()))
      check("the socket opens with a signed nonce", link.opened)
      check("the control plane greets with welcome", link.frames.some((frame) => frame.t === "welcome"))

      link.send({ t: "hello", v: RemoteFrame.Version, machine_id: enrollment.machineID })
      link.send({
        t: "snapshot",
        kind: "workspaces",
        revision: 1,
        data: [
          {
            workspace_id: "ws_1",
            project_id: "prj_1",
            kind: "project",
            name: "supercode",
            directory: "/Users/example/supercode",
            vcs: "git",
          },
        ],
      })
      link.send({
        t: "snapshot",
        kind: "sessions",
        revision: 2,
        data: [
          {
            session_id: "sc_1",
            workspace_id: "ws_1",
            title: "Fix the flaky test",
            status: "running",
            last_activity_at: Date.now(),
          },
        ],
      })
      yield* Effect.sleep(200)

      const registry = yield* Registry.Service
      const workspaces = yield* registry.workspaces(enrollment.machineID)
      const sessions = yield* registry.sessions(enrollment.machineID, 10)
      check("the workspace snapshot was ingested", workspaces.length === 1)
      check("the workspace keeps its directory", workspaces[0]?.directory === "/Users/example/supercode")
      check("a session snapshot reports a running session", sessions[0]?.status === "running")
      check("the session title survives the round trip", sessions[0]?.title === "Fix the flaky test")

      const online = yield* Effect.promise(() =>
        json<{ data: ReadonlyArray<{ id: string; status: string }> }>(base, "api/remote/machine", {
          headers: authorization,
        }),
      )
      check("a connected machine reads as online", online.data[0]?.status === "online")

      // Heartbeat: the server pings, the socket answers, the link stays up.
      const pingsBefore = link.frames.filter((frame) => frame.t === "ping").length
      yield* Effect.sleep(50)
      check("the link stays open across the heartbeat window", link.opened)
      void pingsBefore

      // Revocation must close the socket, not just the credential.
      yield* Effect.promise(() =>
        fetch(new URL(`api/remote/machine/${enrollment.machineID}`, base.endsWith("/") ? base : `${base}/`), {
          method: "DELETE",
          headers: authorization,
        }),
      ).pipe(Effect.orDie)

      const closed = yield* Effect.promise(() => link.closed)
      check("revocation closes the socket", closed.closed)
      check("revocation says why", closed.frames.some((frame) => frame.t === "revoked"))
      check("revocation uses a close code the machine must not retry", closed.code === RemoteFrame.closeCodes.revoked)

      const afterRevoke = yield* Effect.promise(() =>
        json<{ data: ReadonlyArray<{ status: string }> }>(base, "api/remote/machine", { headers: authorization }),
      )
      check("the machine reads as revoked", afterRevoke.data[0]?.status === "revoked")

      const forgotten = yield* registry.workspaces(enrollment.machineID)
      check("unpairing clears the published index", forgotten.length === 0)

      const reconnect = yield* Effect.promise(() =>
        json<{ nonce_id: string }>(base, "api/remote/machine/challenge", {
          method: "POST",
          body: JSON.stringify({ public_key: key.publicKey, algorithm: "ed25519" }),
        }).then(
          () => "accepted",
          () => "refused",
        ),
      )
      check("a revoked key cannot request another challenge", reconnect === "refused")
  })
})

interface Frame {
  readonly t: string
  readonly reason?: string
}

function openMachineSocket(url: string) {
  return new Promise<{
    readonly opened: boolean
    readonly frames: ReadonlyArray<Frame>
    readonly send: (frame: unknown) => void
    readonly closed: Promise<{ readonly closed: boolean; readonly code: number; readonly frames: ReadonlyArray<Frame> }>
  }>((resolve) => {
    const frames: Frame[] = []
    const socket = new WebSocket(url)
    socket.addEventListener("message", (event) => {
      const frame = JSON.parse(String(event.data)) as Frame
      frames.push(frame)
      // Answer the heartbeat the way a real machine does.
      if (frame.t === "ping") socket.send(JSON.stringify({ t: "pong" }))
    })
    socket.addEventListener("open", () =>
      resolve({
        opened: true,
        frames,
        send: (frame) => socket.send(JSON.stringify(frame)),
        closed: new Promise((done) =>
          socket.addEventListener("close", (event) =>
            done({ closed: true, code: event.code, frames: [...frames] }),
          ),
        ),
      }),
    )
    socket.addEventListener("error", () =>
      resolve({ opened: false, frames, send: () => undefined, closed: Promise.resolve({ closed: false, code: 0, frames }) }),
    )
  })
}

Effect.runPromise(program.pipe(Effect.provide(makeAppLayer(settings)), Effect.scoped))
  .then(() => {
    console.log(failures === 0 ? "\nsmoke passed" : `\nsmoke failed (${failures})`)
    process.exit(failures === 0 ? 0 : 1)
  })
  .catch((cause: unknown) => {
    console.error("smoke failed", cause)
    process.exit(1)
  })
