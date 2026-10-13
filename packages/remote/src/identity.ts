export * as Identity from "./identity.js"

import { createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from "node:crypto"
import { Effect, Schema } from "effect"
import { mkdir, readFile, writeFile } from "node:fs/promises"
import { dirname, join } from "node:path"
import { Global } from "@supercode/util/global"

/**
 * The machine's long-lived Ed25519 key.
 *
 * Generated here and never transmitted: pairing registers only the public half,
 * and every connection proves possession by signing a server-issued nonce. A
 * stolen private key is bounded by revocation; a stolen public key is useless.
 */
export interface MachineKey {
  readonly publicKey: string
  readonly privateKey: string
  readonly algorithm: "ed25519"
  readonly created: number
}

const MachineKeyJson = Schema.fromJsonString(
  Schema.Struct({
    publicKey: Schema.String,
    privateKey: Schema.String,
    algorithm: Schema.Literal("ed25519"),
    created: Schema.Number,
  }),
)

export class KeyError extends Schema.TaggedError<KeyError>()("RemoteKeyError", {
  message: Schema.String,
  cause: Schema.optional(Schema.Defect()),
}) {}

/**
 * Everything the connector owns lives under one directory in the state root.
 * Plain `node:fs` rather than the Effect platform service: the connector is a
 * process-local tool that must run under any host that can run the CLI, and
 * asking the caller to provide a filesystem would make it harder to embed.
 */
export const directory = join(Global.Path.state, "remote")

export const keyFile = join(directory, "machine-key.json")

export const enrollmentFile = join(directory, "enrollment.json")

export const writeSecret = (file: string, contents: string) =>
  Effect.tryPromise({
    try: async () => {
      await mkdir(dirname(file), { recursive: true })
      await writeFile(file, contents, { mode: 0o600 })
    },
    catch: (cause) => new KeyError({ message: `Could not write ${file}`, cause }),
  })

export const readSecret = (file: string) =>
  Effect.tryPromise({
    try: () => readFile(file, "utf8"),
    catch: (cause) => new KeyError({ message: `Could not read ${file}`, cause }),
  }).pipe(Effect.option)

/** Creates the key on first use; a second call returns the same key. */
export const loadOrCreate: Effect.Effect<MachineKey, KeyError> = Effect.gen(function* () {
  const existing = yield* readSecret(keyFile)
  if (existing._tag === "Some") {
    return yield* Schema.decodeUnknownEffect(MachineKeyJson)(existing.value).pipe(
      Effect.mapError((cause) => new KeyError({ message: `Unreadable machine key at ${keyFile}`, cause })),
    )
  }
  const pair = generateKeyPairSync("ed25519")
  const key: MachineKey = {
    publicKey: pair.publicKey.export({ format: "der", type: "spki" }).toString("base64url"),
    privateKey: pair.privateKey.export({ format: "der", type: "pkcs8" }).toString("base64url"),
    algorithm: "ed25519",
    created: Date.now(),
  }
  yield* writeSecret(keyFile, JSON.stringify(key, null, 2))
  return key
})

export function signPayload(key: MachineKey, payload: string): string {
  const privateKey = createPrivateKey({
    key: Buffer.from(key.privateKey, "base64url"),
    format: "der",
    type: "pkcs8",
  })
  return sign(null, Buffer.from(payload, "utf8"), privateKey).toString("base64url")
}

/** Local verification only; useful in tests and for a self-check after rotation. */
export function verifyPayload(publicKey: string, payload: string, signature: string): boolean {
  try {
    return verify(
      null,
      Buffer.from(payload, "utf8"),
      createPublicKey({ key: Buffer.from(publicKey, "base64url"), format: "der", type: "spki" }),
      Buffer.from(signature, "base64url"),
    )
  } catch {
    return false
  }
}
