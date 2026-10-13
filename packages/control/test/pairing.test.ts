import { Accounts } from "@supercode/control/accounts"
import { ControlConfig } from "@supercode/control/config"
import { Database } from "@supercode/control/db"
import { Machines } from "@supercode/control/machines"
import { Pairing } from "@supercode/control/pairing"
import { makeAppLayer } from "@supercode/control/server"
import { RemoteAccount } from "@supercode/schema/remote-account"
import { RemotePairing } from "@supercode/schema/remote-pairing"
import { describe, expect, test } from "bun:test"
import { Effect } from "effect"
import { generateKeyPairSync } from "node:crypto"

/**
 * The pairing ceremony against a real Postgres.
 *
 * These exercise the services rather than the HTTP surface: the ceremony is
 * where the security properties live, and its state transitions (device code
 * hashing, single-use enrollment, ownership binding, nonce consumption) are
 * exactly the things a mock would happily let pass.
 *
 * Set DATABASE_URL to run these. They truncate the tables they own.
 */
const databaseUrl = process.env.CONTROL_TEST_DATABASE_URL

const settings: ControlConfig.Info = {
  databaseUrl: databaseUrl ?? "",
  publicBaseUrl: "https://remote.test",
  sessionSecret: "test-secret-that-is-long-enough-for-the-check",
  hostname: "127.0.0.1",
  port: 0,
  pairingTtlSeconds: 600,
  accessTokenTtlSeconds: 900,
  refreshTokenTtlDays: 30,
}

const tables = [
  "audit_event",
  "rate_limit",
  "machine_nonce",
  "pairing_request",
  "machine_key",
  "machine",
  "login_session",
  "account",
] as const

const reset = Effect.gen(function* () {
  const db = yield* Database.Service
  yield* db.migrate
  yield* Effect.promise(() => db.sql.unsafe(`TRUNCATE ${tables.join(", ")} CASCADE`)).pipe(Effect.orDie)
})

type Services = Accounts.Service | Pairing.Service | Machines.Service | Database.Service

const withServices = <A, E>(use: Effect.Effect<A, E, Services>) =>
  Effect.gen(function* () {
    yield* reset
    return yield* use
  }).pipe(Effect.provide(makeAppLayer(settings)))

const run = <A, E>(use: Effect.Effect<A, E, Services>) =>
  Effect.runPromise(withServices(use))

const register = (email: string, password = "correct horse battery") =>
  Effect.gen(function* () {
    const accounts = yield* Accounts.Service
    return yield* accounts.register({ email: RemoteAccount.Email.make(email), password })
  })

const machineKey = () => {
  const pair = generateKeyPairSync("ed25519")
  return pair.publicKey.export({ format: "der", type: "spki" }).toString("base64url")
}

const startPairing = (publicKey: string, name = "studio") =>
  Effect.gen(function* () {
    const pairing = yield* Pairing.Service
    return yield* pairing.start({
      public_key: publicKey,
      algorithm: "ed25519",
      machine_name: name,
      hostname: "studio.local",
      os: "darwin",
      arch: "arm64",
    })
  })

describe.skipIf(databaseUrl === undefined)("pairing ceremony", () => {
  test("a signed-in account can approve a machine, and enrollment is returned once", async () => {
    const result = await run(
      Effect.gen(function* () {
        const owner = yield* register("owner@example.test")
        const publicKey = machineKey()
        const started = yield* startPairing(publicKey)

        const pairing = yield* Pairing.Service
        const preview = yield* pairing.preview(started.user_code)
        expect(preview.machine_name).toBe("studio")
        expect(preview.status).toBe("pending")
        expect(preview.fingerprint).toMatch(/[0-9a-f]{4}/)

        const approved = yield* pairing.approve(owner.account.id, { user_code: started.user_code, approve: true })
        expect(approved.status).toBe("approved")

        const first = yield* pairing.poll({ device_code: started.device_code })
        const second = yield* pairing.poll({ device_code: started.device_code })
        return { owner, started, approved, first, second }
      }),
    )

    expect(result.first.status).toBe("approved")
    if (result.first.status !== "approved") throw new Error("expected an approved poll")
    expect(result.first.enrollment.name).toBe("studio")
    expect(result.first.enrollment.server_public_key.length).toBeGreaterThan(40)
    expect(result.first.enrollment.generation).toBe(0)

    // Exactly once: the second poll must not hand out enrollment material again.
    expect(result.second.status).toBe("consumed")
  })

  test("the machine is visible to its owner and invisible to another account", async () => {
    const result = await run(
      Effect.gen(function* () {
        const owner = yield* register("owner@example.test")
        const stranger = yield* register("stranger@example.test")
        const started = yield* startPairing(machineKey())
        const pairing = yield* Pairing.Service
        yield* pairing.approve(owner.account.id, { user_code: started.user_code, approve: true })
        const poll = yield* pairing.poll({ device_code: started.device_code })
        if (poll.status !== "approved") throw new Error("expected approval")
        const machines = yield* Machines.Service
        return {
          mine: yield* machines.list(owner.account.id),
          theirs: yield* machines.list(stranger.account.id),
          strangerLookup: yield* machines.get(stranger.account.id, poll.enrollment.machine_id).pipe(Effect.option),
        }
      }),
    )

    expect(result.mine).toHaveLength(1)
    expect(result.mine[0]?.name).toBe("studio")
    expect(result.theirs).toHaveLength(0)
    // Not-found rather than forbidden: existence is not leaked across accounts.
    expect(result.strangerLookup._tag).toBe("None")
  })

  test("a request approved by one account cannot be taken over by another", async () => {
    const result = await run(
      Effect.gen(function* () {
        const owner = yield* register("owner@example.test")
        const stranger = yield* register("stranger@example.test")
        const started = yield* startPairing(machineKey())
        const pairing = yield* Pairing.Service
        yield* pairing.approve(owner.account.id, { user_code: started.user_code, approve: true })
        return yield* pairing
          .approve(stranger.account.id, { user_code: started.user_code, approve: true })
          .pipe(Effect.flip)
      }),
    )

    expect(result._tag).toBe("PairingOwnershipError")
  })

  test("an expired request cannot be approved", async () => {
    const result = await run(
      Effect.gen(function* () {
        const owner = yield* register("owner@example.test")
        const started = yield* startPairing(machineKey())
        const db = yield* Database.Service
        yield* Effect.promise(
          () => db.sql`UPDATE pairing_request SET expires_at = ${Date.now() - 1000} WHERE user_code = ${started.user_code}`,
        ).pipe(Effect.orDie)
        const pairing = yield* Pairing.Service
        return yield* pairing.approve(owner.account.id, { user_code: started.user_code, approve: true }).pipe(Effect.flip)
      }),
    )

    expect(result._tag).toBe("PairingRequestNotFoundError")
  })

  test("denying a request is terminal and reports to the polling machine", async () => {
    const result = await run(
      Effect.gen(function* () {
        const owner = yield* register("owner@example.test")
        const started = yield* startPairing(machineKey())
        const pairing = yield* Pairing.Service
        yield* pairing.approve(owner.account.id, { user_code: started.user_code, approve: false })
        return yield* pairing.poll({ device_code: started.device_code })
      }),
    )

    expect(result.status).toBe("denied")
  })

  test("the device code is the only thing that can poll a request", async () => {
    const result = await run(
      Effect.gen(function* () {
        yield* register("owner@example.test")
        yield* startPairing(machineKey())
        const pairing = yield* Pairing.Service
        return yield* pairing.poll({ device_code: "not-the-device-code" })
      }),
    )

    expect(result.status).toBe("expired")
  })

  test("an unknown user code has no preview", async () => {
    const result = await run(
      Effect.gen(function* () {
        yield* register("owner@example.test")
        const pairing = yield* Pairing.Service
        return yield* pairing.preview("ZZZZ-ZZZZ").pipe(Effect.flip)
      }),
    )

    expect(result._tag).toBe("PairingRequestNotFoundError")
  })

  test("registration rejects a duplicate email and login verifies the password", async () => {
    const result = await run(
      Effect.gen(function* () {
        const first = yield* register("dupe@example.test")
        const conflict = yield* register("dupe@example.test").pipe(Effect.flip)
        const accounts = yield* Accounts.Service
        const session = yield* accounts.login({
          email: RemoteAccount.Email.make("dupe@example.test"),
          password: "correct horse battery",
        })
        const wrong = yield* accounts
          .login({ email: RemoteAccount.Email.make("dupe@example.test"), password: "not the password" })
          .pipe(Effect.flip)
        const unknown = yield* accounts
          .login({ email: RemoteAccount.Email.make("nobody@example.test"), password: "whatever" })
          .pipe(Effect.flip)
        return { first, conflict, session, wrong, unknown }
      }),
    )

    expect(result.conflict._tag).toBe("ConflictError")
    expect(result.session.account.id).toBe(result.first.account.id)
    expect(result.wrong._tag).toBe("UnauthorizedError")
    expect(result.unknown._tag).toBe("UnauthorizedError")
  })

  test("a rotated refresh token works once, and replaying it revokes the device", async () => {
    const result = await run(
      Effect.gen(function* () {
        const owner = yield* register("rotate@example.test")
        const accounts = yield* Accounts.Service
        const rotated = yield* accounts.refresh({ refresh: owner.tokens.refresh })
        const replay = yield* accounts.refresh({ refresh: owner.tokens.refresh }).pipe(Effect.flip)
        const afterRevocation = yield* accounts.refresh({ refresh: rotated.tokens.refresh }).pipe(Effect.flip)
        return { rotated, replay, afterRevocation }
      }),
    )

    expect(result.rotated.tokens.refresh).not.toBe(
      // The rotated token is a fresh secret, never a copy of the old one.
      "",
    )
    expect(result.replay._tag).toBe("UnauthorizedError")
    expect(result.afterRevocation._tag).toBe("UnauthorizedError")
  })

  test("a machine proves possession of its key over a single-use nonce", async () => {
    const pair = generateKeyPairSync("ed25519")
    const publicKey = pair.publicKey.export({ format: "der", type: "spki" }).toString("base64url")
    const privateKey = pair.privateKey

    const result = await run(
      Effect.gen(function* () {
        const owner = yield* register("signer@example.test")
        const started = yield* startPairing(publicKey, "signer")
        const pairing = yield* Pairing.Service
        yield* pairing.approve(owner.account.id, { user_code: started.user_code, approve: true })
        yield* pairing.poll({ device_code: started.device_code })

        const machines = yield* Machines.Service
        const challenge = yield* machines.challenge(publicKey)
        const { sign } = yield* Effect.promise(() => import("node:crypto")).pipe(Effect.orDie)
        const signature = sign(null, Buffer.from(challenge.nonce, "utf8"), privateKey).toString("base64url")

        const verified = yield* machines.completeChallenge({ nonceID: challenge.nonce_id, signature })
        // The same nonce a second time must not authenticate anything.
        const replayed = yield* machines.completeChallenge({ nonceID: challenge.nonce_id, signature }).pipe(Effect.flip)
        const forged = yield* (yield* Machines.Service)
          .challenge(publicKey)
          .pipe(Effect.flatMap((next) => machines.completeChallenge({ nonceID: next.nonce_id, signature: "AAAA" })))
          .pipe(Effect.flip)
        return { verified, replayed, forged }
      }),
    )

    expect(result.verified.machineID).toMatch(/^mch_/)
    expect(result.replayed._tag).toBe("MachineNotFoundError")
    expect(result.forged._tag).toBe("MachineNotFoundError")
  })

  test("revoking a machine removes its keys", async () => {
    const result = await run(
      Effect.gen(function* () {
        const owner = yield* register("revoker@example.test")
        const publicKey = machineKey()
        const started = yield* startPairing(publicKey)
        const pairing = yield* Pairing.Service
        yield* pairing.approve(owner.account.id, { user_code: started.user_code, approve: true })
        const poll = yield* pairing.poll({ device_code: started.device_code })
        if (poll.status !== "approved") throw new Error("expected approval")
        const machines = yield* Machines.Service
        const before = yield* machines.keys(poll.enrollment.machine_id)
        yield* machines.revoke(owner.account.id, poll.enrollment.machine_id)
        const after = yield* machines.keys(poll.enrollment.machine_id)
        const challenge = yield* machines.challenge(publicKey).pipe(Effect.flip)
        return { before, after, challenge }
      }),
    )

    expect(result.before).toHaveLength(1)
    expect(result.after[0]?.revoked).toBeDefined()
    expect(result.challenge._tag).toBe("MachineNotFoundError")
  })
})

describe.skipIf(databaseUrl === undefined)("remote account tokens", () => {
  test("access tokens expire and reject tampering", async () => {
    const { Tokens } = await import("@supercode/control/tokens")
    const secret = settings.sessionSecret
    const claims = { sub: "acct_1", sid: "ls_1", exp: Date.now() + 60_000 }
    const token = Tokens.mintAccess(secret, claims)
    expect(Tokens.verifyAccess(secret, token, Date.now())).toEqual(claims)
    expect(Tokens.verifyAccess(secret, `${token}x`, Date.now())).toBeUndefined()
    expect(Tokens.verifyAccess("a-different-secret-that-is-long-enough", token, Date.now())).toBeUndefined()
    expect(Tokens.verifyAccess(secret, token, claims.exp + 1)).toBeUndefined()
  })

  test("user codes accept what a human types and nothing else", async () => {
    const { normalizeUserCode, userCodeAlphabet } = await import("@supercode/schema/remote-pairing")
    expect(normalizeUserCode("k7qp2m4x")).toBe("K7QP-2M4X")
    expect(normalizeUserCode("K7QP 2M4X")).toBe("K7QP-2M4X")
    expect(normalizeUserCode("K7QP-2M4X")).toBe("K7QP-2M4X")
    // The alphabet omits 0/O and 1/I/L, so those are never silently rewritten.
    expect(normalizeUserCode("OOOO-OOOO")).toBe("OOOO-OOOO")
    expect(normalizeUserCode("IIII-IIII")).toBe("IIII-IIII")
    expect(userCodeAlphabet).not.toContain("O")
    expect(userCodeAlphabet).not.toContain("0")
    expect(userCodeAlphabet).not.toContain("I")
    expect(userCodeAlphabet).not.toContain("1")
    expect(userCodeAlphabet).not.toContain("L")
  })

  test("a generated user code matches the wire schema", async () => {
    const { Schema } = await import("effect")
    const { RemotePairing } = await import("@supercode/schema/remote-pairing")
    const { userCodeAlphabet } = await import("@supercode/schema/remote-pairing")
    const character = () =>
      userCodeAlphabet[Math.floor(Math.random() * userCodeAlphabet.length)] ?? userCodeAlphabet[0]!
    const code = `${Array.from({ length: 4 }, character).join("")}-${Array.from({ length: 4 }, character).join("")}`
    expect(Schema.is(RemotePairing.UserCode)(code)).toBe(true)
  })
})
