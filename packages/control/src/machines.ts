export * as Machines from "./machines.js"

import { MachineNotFoundError } from "@supercode/protocol/remote/errors"
import { RemoteMachine } from "@supercode/schema/remote-machine"
import { Context, DateTime, Effect, Layer } from "effect"
import { Audit } from "./audit/audit.js"
import type { ControlConfig } from "./config.js"
import { Database, ms } from "./db.js"
import { Identity } from "./identity.js"

interface MachineRow {
  readonly id: string
  readonly account_id: string
  readonly name: string
  readonly hostname: string | null
  readonly os: string | null
  readonly arch: string | null
  readonly version: string | null
  readonly generation: number
  readonly status: string
  readonly metadata_only: boolean
  readonly last_seen_at: unknown
  readonly created_at: unknown
  readonly revoked_at: unknown
}

interface KeyRow {
  readonly id: string
  readonly machine_id: string
  readonly algorithm: string
  readonly public_key: string
  readonly created_at: unknown
  readonly revoked_at: unknown
  readonly last_used_at: unknown
}

interface NonceRow {
  readonly id: string
  readonly machine_id: string
  readonly nonce: string
  readonly expires_at: unknown
  readonly consumed_at: unknown
}

export interface VerifiedMachine {
  readonly machineID: RemoteMachine.ID
  readonly accountID: string
  readonly name: string
}

export interface Interface {
  readonly list: (accountID: string) => Effect.Effect<ReadonlyArray<RemoteMachine.Info>>
  readonly get: (accountID: string, machineID: RemoteMachine.ID) => Effect.Effect<RemoteMachine.Info, MachineNotFoundError>
  readonly rename: (
    accountID: string,
    machineID: RemoteMachine.ID,
    name: string,
  ) => Effect.Effect<RemoteMachine.Info, MachineNotFoundError>
  readonly revoke: (accountID: string, machineID: RemoteMachine.ID) => Effect.Effect<void, MachineNotFoundError>
  /**
   * Whether the account restricted this machine to metadata-only relaying.
   * The relay consults this on every content-bearing request rather than
   * trusting a cached copy: the flag is a policy the account can change while
   * a socket is live.
   */
  readonly metadataOnly: (machineID: RemoteMachine.ID) => Effect.Effect<boolean>
  readonly keys: (machineID: RemoteMachine.ID) => Effect.Effect<ReadonlyArray<RemoteMachine.KeyInfo>>
  /** Issues a single-use nonce bound to a registered key. */
  readonly challenge: (
    publicKey: string,
  ) => Effect.Effect<RemoteMachine.Challenge, MachineNotFoundError>
  /**
   * Consumes a nonce and verifies the signature over it. Returns the machine
   * only when the nonce is unused, unexpired, and the signature is valid for
   * the key that nonce was issued against.
   */
  readonly completeChallenge: (input: {
    readonly nonceID: string
    readonly signature: string
  }) => Effect.Effect<VerifiedMachine, MachineNotFoundError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/control/Machines") {}

const notFound = () => new MachineNotFoundError({ message: "No such machine" })

const nonceTTLSeconds = 120

/** Machines whose key was issued a nonce keep it here until it is consumed or expires. */
const pendingChallenges = new Map<string, { readonly keyID: string; readonly nonce: string }>()

export function make(
  config: ControlConfig.Info,
): Effect.Effect<Interface, never, Database.Service | Identity.Service | Audit.Service> {
  void config
  return Effect.gen(function* () {
    const db = yield* Database.Service
    const identity = yield* Identity.Service
    const audit = yield* Audit.Service
    const at = (millis: number) => DateTime.makeUnsafe(millis)

    const toInfo = (row: MachineRow): RemoteMachine.Info => ({
      id: RemoteMachine.ID.make(row.id),
      name: row.name,
      ...(row.hostname === null ? {} : { hostname: row.hostname }),
      ...(row.os === null ? {} : { os: row.os }),
      ...(row.arch === null ? {} : { arch: row.arch }),
      ...(row.version === null ? {} : { version: row.version }),
      generation: row.generation,
      status: row.revoked_at !== null ? "revoked" : (row.status as RemoteMachine.Status),
      metadata_only: row.metadata_only,
      ...(row.last_seen_at === null ? {} : { last_seen: at(ms(row.last_seen_at)) }),
      created: at(ms(row.created_at)),
    })

    const select = (accountID: string, machineID: string) =>
      Effect.promise(
        () =>
          db.sql`SELECT * FROM machine WHERE id = ${machineID} AND account_id = ${accountID} LIMIT 1` as Promise<
            ReadonlyArray<MachineRow>
          >,
      ).pipe(Effect.orDie)

    const list: Interface["list"] = (accountID) =>
      Effect.gen(function* () {
        const rows = (yield* Effect.promise(
          () =>
            db.sql`SELECT * FROM machine WHERE account_id = ${accountID} ORDER BY created_at ASC` as Promise<
              ReadonlyArray<MachineRow>
            >,
        ).pipe(Effect.orDie)) as ReadonlyArray<MachineRow>
        return rows.map(toInfo)
      })

    const get: Interface["get"] = (accountID, machineID) =>
      Effect.gen(function* () {
        const rows = yield* select(accountID, machineID)
        const row = rows[0]
        if (row === undefined) return yield* Effect.fail(notFound())
        return toInfo(row)
      })

    const rename: Interface["rename"] = (accountID, machineID, name) =>
      Effect.gen(function* () {
        const rows = (yield* Effect.promise(
          () =>
            db.sql`
              UPDATE machine SET name = ${name}
              WHERE id = ${machineID} AND account_id = ${accountID} AND revoked_at IS NULL
              RETURNING *
            ` as Promise<ReadonlyArray<MachineRow>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<MachineRow>
        const row = rows[0]
        if (row === undefined) return yield* Effect.fail(notFound())
        return toInfo(row)
      })

    const revoke: Interface["revoke"] = (accountID, machineID) =>
      Effect.gen(function* () {
        const timestamp = Date.now()
        const rows = (yield* Effect.promise(
          () =>
            db.sql`
              UPDATE machine SET revoked_at = ${timestamp}, status = 'offline', generation = generation + 1
              WHERE id = ${machineID} AND account_id = ${accountID} AND revoked_at IS NULL
              RETURNING id
            ` as Promise<ReadonlyArray<{ id: string }>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<{ id: string }>
        if (rows[0] === undefined) return yield* Effect.fail(notFound())
        // Revoking the machine revokes every key it could authenticate with, so
        // a rotation cannot leave a usable credential behind.
        yield* Effect.promise(
          () => db.sql`UPDATE machine_key SET revoked_at = ${timestamp} WHERE machine_id = ${machineID} AND revoked_at IS NULL`,
        ).pipe(Effect.orDie)
        yield* audit.record({
          accountID,
          machineID,
          actor: "account",
          action: "machine.revoke",
          target: machineID,
          result: "ok",
        })
      })

    const metadataOnly: Interface["metadataOnly"] = (machineID) =>
      Effect.gen(function* () {
        const rows = (yield* Effect.promise(
          () => db.sql`SELECT metadata_only FROM machine WHERE id = ${machineID} LIMIT 1` as Promise<
            ReadonlyArray<{ metadata_only: boolean }>
          >,
        ).pipe(Effect.orDie)) as ReadonlyArray<{ metadata_only: boolean }>
        return rows[0]?.metadata_only === true
      })

    const keys: Interface["keys"] = (machineID) =>
      Effect.gen(function* () {
        const rows = (yield* Effect.promise(
          () => db.sql`SELECT * FROM machine_key WHERE machine_id = ${machineID} ORDER BY created_at ASC` as Promise<
            ReadonlyArray<KeyRow>
          >,
        ).pipe(Effect.orDie)) as ReadonlyArray<KeyRow>
        return rows.map((row) => ({
          id: RemoteMachine.KeyID.make(row.id),
          algorithm: row.algorithm as RemoteMachine.Algorithm,
          public_key: row.public_key,
          created: at(ms(row.created_at)),
          ...(row.revoked_at === null ? {} : { revoked: at(ms(row.revoked_at)) }),
        }))
      })

    const challenge: Interface["challenge"] = (publicKey) =>
      Effect.gen(function* () {
        const rows = (yield* Effect.promise(
          () =>
            db.sql`
              SELECT id, machine_id FROM machine_key
              WHERE public_key = ${publicKey} AND revoked_at IS NULL
              LIMIT 1
            ` as Promise<ReadonlyArray<{ id: string; machine_id: string }>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<{ id: string; machine_id: string }>
        const key = rows[0]
        if (key === undefined) return yield* Effect.fail(notFound())
        const machineRows = yield* Effect.promise(
          () =>
            db.sql`SELECT id FROM machine WHERE id = ${key.machine_id} AND revoked_at IS NULL LIMIT 1` as Promise<
              ReadonlyArray<{ id: string }>
            >,
        ).pipe(Effect.orDie)
        if (machineRows[0] === undefined) return yield* Effect.fail(notFound())

        const nonceID = RemoteMachine.NonceID.create()
        const nonce = Buffer.from(crypto.getRandomValues(new Uint8Array(32))).toString("base64url")
        const expiresAt = Date.now() + nonceTTLSeconds * 1000
        yield* Effect.promise(
          () =>
            db.sql`
              INSERT INTO machine_nonce (id, machine_id, nonce, created_at, expires_at)
              VALUES (${nonceID}, ${key.machine_id}, ${nonce}, ${Date.now()}, ${expiresAt})
            `,
        ).pipe(Effect.orDie)
        pendingChallenges.set(nonceID, { keyID: key.id, nonce })
        return { nonce_id: nonceID, nonce, expires_at: at(expiresAt) }
      })

    const completeChallenge: Interface["completeChallenge"] = (input) =>
      Effect.gen(function* () {
        const timestamp = Date.now()
        // Consuming the nonce is a single conditional update: the second caller
        // to present the same nonce gets no row, which is what makes replay a
        // no-op rather than a race.
        const consumed = (yield* Effect.promise(
          () =>
            db.sql`
              UPDATE machine_nonce SET consumed_at = ${timestamp}
              WHERE id = ${input.nonceID} AND consumed_at IS NULL AND expires_at > ${timestamp}
              RETURNING machine_id, nonce
            ` as Promise<ReadonlyArray<{ machine_id: string; nonce: string }>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<{ machine_id: string; nonce: string }>
        const nonce = consumed[0]
        if (nonce === undefined) return yield* Effect.fail(notFound())
        pendingChallenges.delete(input.nonceID)

        const keyRows = (yield* Effect.promise(
          () =>
            db.sql`
              SELECT id, machine_id, algorithm, public_key, created_at, revoked_at, last_used_at FROM machine_key
              WHERE machine_id = ${nonce.machine_id} AND revoked_at IS NULL
              ORDER BY created_at DESC
            ` as Promise<ReadonlyArray<KeyRow>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<KeyRow>

        const machineRows = (yield* Effect.promise(
          () =>
            db.sql`SELECT * FROM machine WHERE id = ${nonce.machine_id} AND revoked_at IS NULL LIMIT 1` as Promise<
              ReadonlyArray<MachineRow>
            >,
        ).pipe(Effect.orDie)) as ReadonlyArray<MachineRow>
        const machine = machineRows[0]
        if (machine === undefined) return yield* Effect.fail(notFound())

        const verified = keyRows.find((key) => identity.verify(key.public_key, nonce.nonce, input.signature))
        if (verified === undefined) return yield* Effect.fail(notFound())

        yield* Effect.promise(
          () =>
            db.sql`
              UPDATE machine_key SET last_used_at = ${timestamp} WHERE id = ${verified.id};
            `,
        ).pipe(Effect.orDie)
        yield* Effect.promise(
          () =>
            db.sql`UPDATE machine SET status = 'online', last_seen_at = ${timestamp} WHERE id = ${machine.id}`,
        ).pipe(Effect.orDie)

        return {
          machineID: RemoteMachine.ID.make(machine.id),
          accountID: machine.account_id,
          name: machine.name,
        } satisfies VerifiedMachine
      })

    return { list, get, rename, revoke, metadataOnly, keys, challenge, completeChallenge } satisfies Interface
  })
}

export function layer(config: ControlConfig.Info) {
  return Layer.effect(Service, make(config))
}
