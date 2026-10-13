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
  })
})

Effect.runPromise(program.pipe(Effect.provide(makeAppLayer(settings)), Effect.scoped))
  .then(() => {
    console.log(failures === 0 ? "\nsmoke passed" : `\nsmoke failed (${failures})`)
    process.exit(failures === 0 ? 0 : 1)
  })
  .catch((cause: unknown) => {
    console.error("smoke failed", cause)
    process.exit(1)
  })
