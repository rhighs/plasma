export * as Pairing from "./pairing.js"

import { PairingOwnershipError, PairingRequestNotFoundError } from "@supercode/protocol/remote/errors"
import { RemoteMachine } from "@supercode/schema/remote-machine"
import { RemotePairing, userCodeAlphabet } from "@supercode/schema/remote-pairing"
import { Context, DateTime, Effect, Layer } from "effect"
import { Audit } from "./audit/audit.js"
import type { ControlConfig } from "./config.js"
import { Database, ms } from "./db.js"
import { Identity } from "./identity.js"
import { Tokens } from "./tokens.js"

interface RequestRow {
  readonly id: string
  readonly device_code_hash: string
  readonly user_code: string
  readonly public_key: string
  readonly algorithm: string
  readonly machine_name: string
  readonly hostname: string | null
  readonly os: string | null
  readonly arch: string | null
  readonly version: string | null
  readonly created_at: unknown
  readonly expires_at: unknown
  readonly approved_by: string | null
  readonly approved_at: unknown
  readonly denied_at: unknown
  readonly consumed_at: unknown
  readonly machine_id: string | null
}

export interface Interface {
  readonly start: (input: RemotePairing.StartInput) => Effect.Effect<RemotePairing.StartResult>
  readonly poll: (input: RemotePairing.PollInput) => Effect.Effect<RemotePairing.PollResult>
  readonly preview: (userCode: string) => Effect.Effect<RemotePairing.Preview, PairingRequestNotFoundError>
  readonly approve: (
    accountID: string,
    input: RemotePairing.ApproveInput,
  ) => Effect.Effect<RemotePairing.Preview, PairingRequestNotFoundError | PairingOwnershipError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/control/Pairing") {}

const notFound = () => new PairingRequestNotFoundError({ message: "No such pairing request" })

function freshUserCode() {
  const bytes = crypto.getRandomValues(new Uint8Array(8))
  const body = Array.from(bytes, (byte) => userCodeAlphabet[byte % userCodeAlphabet.length]).join("")
  return `${body.slice(0, 4)}-${body.slice(4)}` as RemotePairing.UserCode
}

export function make(
  config: ControlConfig.Info,
): Effect.Effect<Interface, never, Database.Service | Identity.Service | Audit.Service> {
  return Effect.gen(function* () {
    const db = yield* Database.Service
    const identity = yield* Identity.Service
    const audit = yield* Audit.Service
    const at = (millis: number) => DateTime.makeUnsafe(millis)

    const byUserCode = (userCode: string) =>
      Effect.promise(
        () =>
          db.sql`SELECT * FROM pairing_request WHERE user_code = ${userCode} LIMIT 1` as Promise<
            ReadonlyArray<RequestRow>
          >,
      ).pipe(Effect.orDie)

    const byDeviceCode = (deviceCode: string) =>
      Effect.promise(
        () =>
          db.sql`SELECT * FROM pairing_request WHERE device_code_hash = ${Tokens.hashToken(deviceCode)} LIMIT 1` as Promise<
            ReadonlyArray<RequestRow>
          >,
      ).pipe(Effect.orDie)

    const statusOf = (row: RequestRow, timestamp: number): RemotePairing.Status => {
      if (row.consumed_at !== null) return "consumed"
      if (row.denied_at !== null) return "denied"
      if (ms(row.expires_at) <= timestamp) return "expired"
      if (row.machine_id !== null) return "approved"
      return "pending"
    }

    const previewOf = (row: RequestRow): RemotePairing.Preview => ({
      user_code: RemotePairing.UserCode.make(row.user_code),
      machine_name: row.machine_name,
      ...(row.hostname === null ? {} : { hostname: row.hostname }),
      ...(row.os === null ? {} : { os: row.os }),
      ...(row.arch === null ? {} : { arch: row.arch }),
      fingerprint: identity.fingerprint(row.public_key),
      expires_at: at(ms(row.expires_at)),
      status: statusOf(row, Date.now()),
    })

    const start: Interface["start"] = (input) =>
      Effect.gen(function* () {
        const timestamp = Date.now()
        const expiresAt = timestamp + config.pairingTtlSeconds * 1000
        const deviceCode = Buffer.from(crypto.getRandomValues(new Uint8Array(32))).toString("base64url")

        // The user code is short by design, so a collision is a retry, not a
        // failure. The unique index is what decides, not a pre-read.
        let userCode = freshUserCode()
        for (let attempt = 0; attempt < 5; attempt++) {
          const inserted = (yield* Effect.promise(
            () =>
              db.sql`
                INSERT INTO pairing_request (
                  id, device_code_hash, user_code, public_key, algorithm, machine_name,
                  hostname, os, arch, version, created_at, expires_at
                ) VALUES (
                  ${RemotePairing.RequestID.create()}, ${Tokens.hashToken(deviceCode)}, ${userCode},
                  ${input.public_key}, ${input.algorithm}, ${input.machine_name},
                  ${input.hostname ?? null}, ${input.os ?? null}, ${input.arch ?? null}, ${input.version ?? null},
                  ${timestamp}, ${expiresAt}
                )
                ON CONFLICT (user_code) DO NOTHING
                RETURNING user_code
              ` as Promise<ReadonlyArray<{ user_code: string }>>,
          ).pipe(Effect.orDie)) as ReadonlyArray<{ user_code: string }>
          if (inserted[0] !== undefined) break
          userCode = freshUserCode()
        }

        return {
          device_code: deviceCode,
          user_code: userCode,
          expires_at: at(expiresAt),
          verification_url: `${config.publicBaseUrl}/pair?code=${encodeURIComponent(userCode)}`,
          interval_seconds: 3,
        } satisfies RemotePairing.StartResult
      })

    const poll: Interface["poll"] = (input) =>
      Effect.gen(function* () {
        const rows = yield* byDeviceCode(input.device_code)
        const row = rows[0]
        const timestamp = Date.now()
        if (row === undefined) return { status: "expired" } satisfies RemotePairing.PollResult

        const status = statusOf(row, timestamp)
        if (status === "denied") return { status: "denied" } satisfies RemotePairing.PollResult
        if (status === "expired") return { status: "expired" } satisfies RemotePairing.PollResult
        if (status === "consumed" || row.machine_id === null)
          return status === "consumed"
            ? ({ status: "consumed" } satisfies RemotePairing.PollResult)
            : ({ status: "pending", interval_seconds: 3 } satisfies RemotePairing.PollResult)

        // Enrollment is returned exactly once. The conditional update is the
        // handoff: whoever wins it gets the material, and a retry sees
        // `consumed` rather than a second copy.
        const claimed = (yield* Effect.promise(
          () =>
            db.sql`
              UPDATE pairing_request SET consumed_at = ${timestamp}
              WHERE id = ${row.id} AND consumed_at IS NULL
              RETURNING machine_id
            ` as Promise<ReadonlyArray<{ machine_id: string }>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<{ machine_id: string }>
        const machineID = claimed[0]?.machine_id
        if (machineID === undefined) return { status: "consumed" } satisfies RemotePairing.PollResult

        const machine = (yield* Effect.promise(
          () =>
            db.sql`SELECT name, generation FROM machine WHERE id = ${machineID} LIMIT 1` as Promise<
              ReadonlyArray<{ name: string; generation: number }>
            >,
        ).pipe(Effect.orDie)) as ReadonlyArray<{ name: string; generation: number }>
        const record = machine[0]
        if (record === undefined) return { status: "expired" } satisfies RemotePairing.PollResult

        // Resolved on the first enrollment the process issues, not when the
        // service graph is built: the identity lives in a table the migration
        // step creates, and the graph is built before migrations run.
        const serverPublicKey = yield* identity.publicKey

        return {
          status: "approved",
          enrollment: {
            machine_id: RemoteMachine.ID.make(machineID),
            name: record.name,
            server_public_key: serverPublicKey,
            generation: record.generation,
          },
        } satisfies RemotePairing.PollResult
      })

    const preview: Interface["preview"] = (userCode) =>
      Effect.gen(function* () {
        const rows = yield* byUserCode(userCode)
        const row = rows[0]
        if (row === undefined) return yield* Effect.fail(notFound())
        const status = statusOf(row, Date.now())
        if (status === "expired" || status === "consumed" || status === "denied")
          return yield* Effect.fail(notFound())
        if (status === "approved" && row.approved_by === null) return yield* Effect.fail(notFound())
        return previewOf(row)
      })

    const approve: Interface["approve"] = (accountID, input) =>
      Effect.gen(function* () {
        const rows = yield* byUserCode(input.user_code)
        const row = rows[0]
        const timestamp = Date.now()
        if (row === undefined) return yield* Effect.fail(notFound())
        const status = statusOf(row, timestamp)
        if (status === "expired" || status === "consumed" || status === "denied")
          return yield* Effect.fail(notFound())

        // Once a request belongs to an account, no other account may touch it,
        // and no account may re-approve it into a second machine.
        if (row.approved_by !== null && row.approved_by !== accountID)
          return yield* Effect.fail(
            new PairingOwnershipError({ message: "This pairing request was approved by another account" }),
          )
        if (row.approved_by === accountID) return previewOf(row)

        if (!input.approve) {
          yield* Effect.promise(
            () => db.sql`UPDATE pairing_request SET denied_at = ${timestamp} WHERE id = ${row.id} AND denied_at IS NULL`,
          ).pipe(Effect.orDie)
          yield* audit.record({
            accountID,
            actor: "account",
            action: "machine.pair",
            target: row.id,
            result: "denied",
          })
          return previewOf({ ...row, denied_at: timestamp })
        }

        const machineID = RemoteMachine.ID.create()
        const machineName = row.machine_name
        yield* Effect.promise(
          () =>
            db.sql`
              INSERT INTO machine (id, account_id, name, hostname, os, arch, version, generation, status, created_at)
              VALUES (${machineID}, ${accountID}, ${machineName}, ${row.hostname}, ${row.os}, ${row.arch}, ${row.version}, 0, 'offline', ${timestamp})
            `,
        ).pipe(Effect.orDie)
        yield* Effect.promise(
          () =>
            db.sql`
              INSERT INTO machine_key (id, machine_id, algorithm, public_key, created_at)
              VALUES (${RemoteMachine.KeyID.create()}, ${machineID}, ${row.algorithm}, ${row.public_key}, ${timestamp})
            `,
        ).pipe(Effect.orDie)
        yield* Effect.promise(
          () =>
            db.sql`
              UPDATE pairing_request
              SET approved_by = ${accountID}, approved_at = ${timestamp}, machine_id = ${machineID}
              WHERE id = ${row.id} AND approved_by IS NULL
            `,
        ).pipe(Effect.orDie)
        yield* audit.record({
          accountID,
          machineID,
          actor: "account",
          action: "machine.pair",
          target: machineID,
          result: "ok",
        })

        return previewOf({ ...row, approved_by: accountID, machine_id: machineID })
      })

    return { start, poll, preview, approve } satisfies Interface
  })
}

export function layer(config: ControlConfig.Info) {
  return Layer.effect(Service, make(config))
}
