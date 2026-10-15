export * as RemoteMachine from "./remote-machine.js"

import { Schema } from "effect"
import { ascending } from "./identifier.js"
import { DateTimeUtcFromMillis, NonNegativeInt, optional, statics } from "./schema.js"

/**
 * A machine paired to an account. The private key never leaves the machine:
 * only the public half is registered here, and every connection proves
 * possession by signing a server-issued single-use nonce.
 */
export const ID = Schema.String.check(Schema.isStartsWith("mch_")).pipe(
  Schema.brand("RemoteMachine.ID"),
  statics((schema) => ({ create: () => schema.make("mch_" + ascending()) })),
)
export type ID = typeof ID.Type

export const KeyID = Schema.String.check(Schema.isStartsWith("key_")).pipe(
  Schema.brand("RemoteMachine.KeyID"),
  statics((schema) => ({ create: () => schema.make("key_" + ascending()) })),
)
export type KeyID = typeof KeyID.Type

export const NonceID = Schema.String.check(Schema.isStartsWith("non_")).pipe(
  Schema.brand("RemoteMachine.NonceID"),
  statics((schema) => ({ create: () => schema.make("non_" + ascending()) })),
)
export type NonceID = typeof NonceID.Type

export const Algorithm = Schema.Literals(["ed25519"]).annotate({ identifier: "RemoteMachine.Algorithm" })
export type Algorithm = typeof Algorithm.Type

/** Registration status. `offline` means the key is valid but no socket is attached. */
export const Status = Schema.Literals(["online", "offline", "revoked"]).annotate({ identifier: "RemoteMachine.Status" })
export type Status = typeof Status.Type

export const Name = Schema.String.check(Schema.isMinLength(1), Schema.isMaxLength(120))
export type Name = typeof Name.Type

export interface Info extends Schema.Schema.Type<typeof Info> {}
export const Info = Schema.Struct({
  id: ID,
  name: Name,
  hostname: optional(Schema.String),
  os: optional(Schema.String),
  arch: optional(Schema.String),
  version: optional(Schema.String),
  generation: NonNegativeInt,
  status: Status,
  /**
   * The account restricted this machine to metadata-only relaying.
   * Content-bearing methods are refused by the control plane, and clients
   * render the policy state instead of an empty transcript.
   */
  metadata_only: Schema.Boolean,
  last_seen: optional(DateTimeUtcFromMillis),
  created: DateTimeUtcFromMillis,
}).annotate({ identifier: "RemoteMachine.Info" })

/** The public half of a machine key. Never carries private material. */
export interface KeyInfo extends Schema.Schema.Type<typeof KeyInfo> {}
export const KeyInfo = Schema.Struct({
  id: KeyID,
  algorithm: Algorithm,
  public_key: Schema.String,
  created: DateTimeUtcFromMillis,
  revoked: optional(DateTimeUtcFromMillis),
}).annotate({ identifier: "RemoteMachine.KeyInfo" })

/**
 * Single-use challenge issued before a socket upgrade. The machine signs
 * `nonce` and presents `nonce_id` in its `hello` frame; the nonce is consumed
 * on use so a captured frame cannot be replayed.
 */
export interface Challenge extends Schema.Schema.Type<typeof Challenge> {}
export const Challenge = Schema.Struct({
  nonce_id: NonceID,
  nonce: Schema.String,
  expires_at: DateTimeUtcFromMillis,
}).annotate({ identifier: "RemoteMachine.Challenge" })

export const ChallengeInput = Schema.Struct({
  public_key: Schema.String,
  algorithm: Algorithm,
}).annotate({ identifier: "RemoteMachine.ChallengeInput" })
export interface ChallengeInput extends Schema.Schema.Type<typeof ChallengeInput> {}

export const RenameInput = Schema.Struct({
  name: Name,
}).annotate({ identifier: "RemoteMachine.RenameInput" })
export interface RenameInput extends Schema.Schema.Type<typeof RenameInput> {}

export const MachineList = Schema.Struct({
  data: Schema.Array(Info),
}).annotate({ identifier: "RemoteMachine.MachineList" })
export interface MachineList extends Schema.Schema.Type<typeof MachineList> {}
