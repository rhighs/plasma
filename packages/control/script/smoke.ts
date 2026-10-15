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
const { Link } = await import("@supercode/remote/link")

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

interface AnyFrame {
  readonly t: string
  readonly id?: string
  readonly ok?: boolean
  readonly status?: string
  readonly data?: unknown
  readonly event?: unknown
  readonly reason?: string
  readonly session_id?: string
  readonly error?: { code?: string }
}

/** A collector for a WebSocket: frames arrive in an array that assertions read. */
function openSocket(url: string) {
  return new Promise<{
    readonly opened: boolean
    readonly frames: ReadonlyArray<AnyFrame>
    readonly send: (frame: unknown) => void
    readonly find: (predicate: (frame: AnyFrame) => boolean) => AnyFrame | undefined
    readonly waitFor: (predicate: (frame: AnyFrame) => boolean, timeoutMs?: number) => Promise<void>
    readonly closeInfo: () => { readonly code: number; readonly reason: string } | undefined
  }>((resolve) => {
    const frames: AnyFrame[] = []
    const socket = new WebSocket(url)
    let closeInfo: { code: number; reason: string } | undefined
    const settle = (opened: boolean) =>
      resolve({
        opened,
        frames,
        send: (frame) => socket.send(JSON.stringify(frame)),
        find: (predicate) => frames.find(predicate),
        closeInfo: () => closeInfo,
        waitFor: (predicate, timeoutMs = 5_000) =>
          new Promise<void>((done, fail) => {
            const deadline = Date.now() + timeoutMs
            const poll = () => {
              if (frames.some(predicate)) return done()
              if (Date.now() > deadline) return fail(new Error("timed out waiting for a frame"))
              setTimeout(poll, 20)
            }
            poll()
          }),
      })
    socket.addEventListener("message", (event) => {
      const frame = JSON.parse(String(event.data)) as AnyFrame
      frames.push(frame)
      if (frame.t === "ping") socket.send(JSON.stringify({ t: "pong" }))
    })
    socket.addEventListener("close", (event) => void (closeInfo = { code: event.code, reason: event.reason ?? "" }))
    socket.addEventListener("open", () => settle(true))
    socket.addEventListener("error", () => settle(false))
  })
}

/**
 * What the smoke machine serves: a session list echo, the replay read for one
 * anchor, and a refusal for everything else.
 */
const smokeAnswer = (frame: { readonly id: string; readonly method: string; readonly params: Record<string, unknown> }) => {
  if (frame.method === "session.list")
    return { t: "res", id: frame.id, ok: true, data: { echoed: frame.method } } as const
  if (frame.method !== "session.messages")
    return {
      t: "res",
      id: frame.id,
      ok: false,
      error: { code: "unsupported", message: "the connector does not serve this method" },
    } as const
  // One anchor resolves; every other is outside this made-up session's history.
  if (frame.params["anchor"] === "msg_1")
    return { t: "res", id: frame.id, ok: true, data: { messages: [{ id: "msg_2" }], anchor: "msg_2" } } as const
  return { t: "res", id: frame.id, ok: false, error: { code: "anchor_unavailable" } } as const
}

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

      const stranger = yield* Effect.promise(() =>
        json<{ tokens: { access: string } }>(base, "api/remote/account", {
          method: "POST",
          body: JSON.stringify({ email: "stranger@example.test", password: "another-long-password" }),
        }),
      )
      const strangerWorkspaces = yield* Effect.promise(() =>
        fetch(new URL(`api/remote/machine/${enrollment.machineID}/workspace`, base.endsWith("/") ? base : `${base}/`), {
          headers: { authorization: `Bearer ${stranger.tokens.access}` },
        }).then((response) => response.status),
      )
      // Not-found, not an empty list: another account must not learn that the
      // machine exists.
      check("another account cannot read a machine it does not own", strangerWorkspaces === 404)

      // --- the machine link, driven by the connector's own client ----------
      const key = yield* Identity.loadOrCreate
      let welcome: { heartbeat_ms: number; v: number } | undefined
      let stopped = false

      yield* Link.run({
        serverURL: base,
        key,
        enrollment,
        snapshot: () =>
          Effect.succeed({
            workspaces: [
              {
                workspace_id: "prj_1",
                project_id: "prj_1",
                kind: "project" as const,
                name: "supercode",
                directory: "/Users/example/supercode",
                vcs: "git",
              },
            ],
            sessions: [
              {
                session_id: "sc_1",
                workspace_id: "prj_1",
                title: "Fix the flaky test",
                status: "running" as const,
                last_activity_at: Date.now(),
              },
            ],
          }),
        onConnected: (frame) => Effect.sync(() => void (welcome = frame)),
        handlers: {
          onRequest: (frame) => Effect.succeed(smokeAnswer(frame)),
        },
      }).pipe(
        Effect.ensuring(Effect.sync(() => void (stopped = true))),
        Effect.forkScoped({ startImmediately: true }),
      )

      yield* waitFor(() => welcome !== undefined, 10_000, "the connector to establish the link")
      check("the connector completes the handshake", welcome?.v === RemoteFrame.Version)
      check("the control plane states a heartbeat interval", (welcome?.heartbeat_ms ?? 0) > 0)

      // The connector sends snapshots immediately after the handshake; give the
      // frames time to land before reading the index back.
      yield* Effect.sleep(300)

      const registry = yield* Registry.Service
      const workspaces = yield* registry.workspaces(enrollment.machineID)
      const sessions = yield* registry.sessions(enrollment.machineID, 10)
      check("the connector published its workspaces", workspaces.length === 1)
      check("the workspace keeps its directory", workspaces[0]?.directory === "/Users/example/supercode")
      check("the connector published its sessions", sessions.length === 1)
      check("a running session is reported as running", sessions[0]?.status === "running")
      check("the session title survives the round trip", sessions[0]?.title === "Fix the flaky test")

      const online = yield* Effect.promise(() =>
        json<{ data: ReadonlyArray<{ status: string }> }>(base, "api/remote/machine", { headers: authorization }),
      )
      check("a connected machine reads as online", online.data[0]?.status === "online")

      // The read API is what an app actually opens with.
      const readWorkspaces = yield* Effect.promise(() =>
        json<{ revision: number; data: ReadonlyArray<{ directory: string }> }>(
          base,
          `api/remote/machine/${enrollment.machineID}/workspace`,
          { headers: authorization },
        ),
      )
      check("the workspace list is served over HTTP", readWorkspaces.data.length === 1)
      check("the workspace list carries a revision", readWorkspaces.revision > 0)

      const readSessions = yield* Effect.promise(() =>
        json<{ revision: number; data: ReadonlyArray<{ title?: string }> }>(
          base,
          `api/remote/machine/${enrollment.machineID}/session`,
          { headers: authorization },
        ),
      )
      check("the session list is served over HTTP", readSessions.data.length === 1)
      check("the session list carries the published title", readSessions.data[0]?.title === "Fix the flaky test")

      // --- the client link --------------------------------------------------
      const ticket = yield* Effect.promise(() =>
        json<{ ticket: string; expires_in: number }>(base, "api/remote/client/ticket", {
          method: "POST",
          headers: authorization,
          body: JSON.stringify({ label: "smoke client" }),
        }),
      )
      check("the control plane mints a socket ticket", ticket.ticket.length > 20)

      const clientURL = new URL(`${RemoteFrame.clientSocketPath}`, base)
      clientURL.protocol = clientURL.protocol === "https:" ? "wss:" : "ws:"
      clientURL.searchParams.set(RemoteFrame.ticketQuery, ticket.ticket)
      const client = yield* Effect.promise(() => openSocket(clientURL.toString()))
      check("the client socket opens with a ticket", client.opened)
      check("the control plane greets the client", client.frames.some((frame) => frame.t === "welcome"))

      client.send({ t: "sub", machine_id: enrollment.machineID })
      yield* Effect.sleep(120)

      // An allowlisted method is forwarded to the machine and answered.
      client.send({
        t: "req",
        id: "rq_allowed",
        method: "session.list",
        params: { machine_id: enrollment.machineID },
      })
      yield* Effect.promise(() => client.waitFor((frame) => frame.id === "rq_allowed", 8_000)).pipe(
        Effect.catchCause(() => Effect.void),
      )
      const allowed = client.find((frame) => frame.id === "rq_allowed")
      check("an allowlisted method reaches the machine and comes back", allowed?.ok === true)
      check("the machine's answer is the one delivered", JSON.stringify(allowed?.data) === '{"echoed":"session.list"}')

      // Anything outside the allowlist is refused here, before the machine sees it.
      client.send({
        t: "req",
        id: "rq_denied",
        method: "fs.write",
        params: { machine_id: enrollment.machineID },
      })
      yield* Effect.promise(() => client.waitFor((frame) => frame.id === "rq_denied", 8_000)).pipe(
        Effect.catchCause(() => Effect.void),
      )
      const denied = client.find((frame) => frame.id === "rq_denied")
      check("a method outside the allowlist is refused", denied?.ok === false)
      check(
        "the refusal says it was the allowlist, not the machine",
        denied?.error?.code === "method_not_allowed",
      )

      // --- replay from an anchor -------------------------------------------
      // A subscription carries the last message the client holds, and the
      // control plane asks the machine for the window that follows it.
      client.send({ t: "sub", machine_id: enrollment.machineID, session_id: "sc_1", anchor: "msg_1" })
      yield* Effect.promise(() => client.waitFor((frame) => frame.t === "evt", 8_000)).pipe(
        Effect.catchCause(() => Effect.void),
      )
      const windowFrame = client.find((frame) => frame.t === "evt")
      check(
        "a subscription with an anchor is served the forward window",
        JSON.stringify(windowFrame?.event) ===
          JSON.stringify({ type: "replay.window", messages: [{ id: "msg_2" }], anchor: "msg_2" }),
      )

      client.send({ t: "sub", machine_id: enrollment.machineID, session_id: "sc_2", anchor: "msg_gone" })
      yield* Effect.promise(() => client.waitFor((frame) => frame.t === "resync_required", 8_000)).pipe(
        Effect.catchCause(() => Effect.void),
      )
      const resync = client.find((frame) => frame.t === "resync_required")
      check(
        "an anchor the machine cannot serve is an explicit resync",
        resync?.reason === "anchor_unavailable" && resync?.session_id === "sc_2",
      )

      // A subscription is a read of the machine, so it takes the ownership check.
      client.send({ t: "sub", machine_id: "mch_not_mine" })
      yield* Effect.sleep(80)

      // Revocation must stop the connector, not just the credential.
      yield* Effect.promise(() =>
        fetch(new URL(`api/remote/machine/${enrollment.machineID}`, base.endsWith("/") ? base : `${base}/`), {
          method: "DELETE",
          headers: authorization,
        }),
      ).pipe(Effect.orDie)

      yield* waitFor(() => stopped, 5_000, "the connector to stop after revocation")
      check("revocation stops the connector instead of retrying", stopped)

      // Every client stream for an unpaired machine ends at the same moment:
      // a subscriber is not left watching a machine that is no longer there.
      yield* waitFor(() => client.closeInfo() !== undefined, 5_000, "the client stream to close")
      check(
        "unpairing closes the client stream with the revoked close code",
        client.closeInfo()?.code === RemoteFrame.closeCodes.revoked,
      )

      const reused = yield* Effect.promise(() =>
        new Promise<number>((resolve) => {
          const retry = new WebSocket(clientURL.toString())
          retry.addEventListener("open", () => resolve(101))
          retry.addEventListener("error", () => resolve(401))
          retry.addEventListener("close", (event) => resolve(event.code === 1006 ? 401 : 101))
        }),
      )
      check("a ticket cannot be redeemed twice", reused === 401)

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

Effect.runPromise(program.pipe(Effect.provide(makeAppLayer(settings)), Effect.scoped))
  .then(() => {
    // `process.exit` truncates buffered writes on a pipe, so flush first.
    process.stdout.write(failures === 0 ? "\nsmoke passed\n" : `\nsmoke failed (${failures})\n`)
    process.exitCode = failures === 0 ? 0 : 1
  })
  .catch((cause: unknown) => {
    console.error("smoke failed", cause)
    process.exitCode = 1
  })
