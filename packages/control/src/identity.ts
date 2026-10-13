export * as Identity from "./identity.js"

import { createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from "node:crypto"
import { Context, Effect, Layer } from "effect"
import { Database } from "./db.js"

/**
 * The control plane's own long-lived Ed25519 identity.
 *
 * It exists from the first release even though only the relay will use it for
 * now: the pairing enrollment hands this public key to the machine, and
 * changing it later would mean re-pairing every machine. Better to mint it once
 * and grow into it.
 *
 * The private key lives in the same database as everything else, which is
 * already the trust anchor for this service. It is not a second secret to
 * protect, and it does not protect anything the database does not already hold.
 */
const singletonID = "control"

export interface Interface {
  /**
   * Resolved lazily rather than at construction: the key is created on first
   * use, so building the service graph never depends on a table that the
   * migration step — which runs after construction — has yet to create.
   */
  readonly publicKey: Effect.Effect<string>
  readonly algorithm: "ed25519"
  readonly sign: (payload: string) => Effect.Effect<string>
  /** Verifies a machine-supplied signature against a machine-supplied public key. */
  readonly verify: (publicKey: string, payload: string, signature: string) => boolean
  /** A stable, non-secret fingerprint of any Ed25519 public key. */
  readonly fingerprint: (publicKey: string) => string
}

export class Service extends Context.Service<Service, Interface>()("@supercode/control/Identity") {}

interface KeyRow {
  readonly public_key: string
  readonly private_key: string
}

const publicKeyObject = (publicKey: string) =>
  createPublicKey({ key: Buffer.from(publicKey, "base64url"), format: "der", type: "spki" })

const privateKeyObject = (privateKey: string) =>
  createPrivateKey({ key: Buffer.from(privateKey, "base64url"), format: "der", type: "pkcs8" })

export function make(): Effect.Effect<Interface, never, Database.Service> {
  return Effect.gen(function* () {
    const db = yield* Database.Service

    const read = () =>
      Effect.promise(
        () =>
          db.sql`SELECT public_key, private_key FROM service_identity WHERE id = ${singletonID} LIMIT 1` as Promise<
            ReadonlyArray<KeyRow>
          >,
      ).pipe(Effect.orDie)

    // Memoized in a plain variable: the service is built once per layer, so a
    // second read is only ever a second call within the same process.
    let cached: KeyRow | undefined
    const resolve = Effect.gen(function* () {
      if (cached !== undefined) return cached
      const found = yield* read()
      if (found[0] !== undefined) {
        cached = found[0]
        return found[0]
      }

      const pair = generateKeyPairSync("ed25519")
      const created: KeyRow = {
        public_key: pair.publicKey.export({ format: "der", type: "spki" }).toString("base64url"),
        private_key: pair.privateKey.export({ format: "der", type: "pkcs8" }).toString("base64url"),
      }
      const inserted = (yield* Effect.promise(
        () =>
          db.sql`
            INSERT INTO service_identity (id, algorithm, public_key, private_key, created_at)
            VALUES (${singletonID}, 'ed25519', ${created.public_key}, ${created.private_key}, ${Date.now()})
            ON CONFLICT (id) DO NOTHING
            RETURNING public_key, private_key
          ` as Promise<ReadonlyArray<KeyRow>>,
      ).pipe(Effect.orDie)) as ReadonlyArray<KeyRow>
      // A concurrent first boot may have won the insert; the winner's key is the one that counts.
      const row = inserted[0] ?? (yield* read())[0]
      if (row === undefined) return yield* Effect.die(new Error("service identity could not be created"))
      cached = row
      return row
    })

    return {
      publicKey: resolve.pipe(Effect.map((row) => row.public_key)),
      algorithm: "ed25519",
      sign: (payload: string) =>
        resolve.pipe(
          Effect.map((row) =>
            sign(null, Buffer.from(payload, "utf8"), privateKeyObject(row.private_key)).toString("base64url"),
          ),
        ),
      verify: (publicKey: string, payload: string, signature: string) => {
        try {
          return verify(
            null,
            Buffer.from(payload, "utf8"),
            publicKeyObject(publicKey),
            Buffer.from(signature, "base64url"),
          )
        } catch {
          return false
        }
      },
      fingerprint: (publicKey: string) => {
        const hasher = new Bun.CryptoHasher("sha256")
        hasher.update(publicKey)
        const hex = hasher.digest("hex").slice(0, 32)
        return hex.replace(/(.{4})(?=.)/g, "$1:")
      },
    } satisfies Interface
  })
}

export const layer = Layer.effect(Service, make())
