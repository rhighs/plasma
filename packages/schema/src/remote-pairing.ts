export * as RemotePairing from "./remote-pairing.js"

import { Schema } from "effect"
import { ascending } from "./identifier.js"
import { DateTimeUtcFromMillis, NonNegativeInt, optional, statics } from "./schema.js"
import { Algorithm, ID as MachineID, Name as MachineName } from "./remote-machine.js"

export const RequestID = Schema.String.check(Schema.isStartsWith("pair_")).pipe(
  Schema.brand("RemotePairing.RequestID"),
  statics((schema) => ({ create: () => schema.make("pair_" + ascending()) })),
)
export type RequestID = typeof RequestID.Type

/**
 * Human-transcribable code from an unambiguous alphabet: no 0/O, 1/I/L.
 * Rendered as `XXXX-XXXX`; matched case-insensitively after stripping separators.
 */
const alphabet = "23456789ABCDEFGHJKMNPQRSTUVWXYZ"
export const UserCode = Schema.String.check(
  Schema.isPattern(/^[23456789ABCDEFGHJKMNPQRSTUVWXYZ]{4}-[23456789ABCDEFGHJKMNPQRSTUVWXYZ]{4}$/),
).pipe(Schema.brand("RemotePairing.UserCode"))
export type UserCode = typeof UserCode.Type

export const userCodeAlphabet = alphabet

/**
 * Accepts what a human types (lowercase, missing or extra separators, stray
 * whitespace) and returns the canonical `XXXX-XXXX` form. The alphabet omits
 * 0/O and 1/I/L entirely, so ambiguous characters are never silently rewritten
 * — they fail validation instead.
 */
export function normalizeUserCode(input: string): string {
  const cleaned = input.toUpperCase().replace(/[^0-9A-Z]/g, "")
  return cleaned.length === 8 ? `${cleaned.slice(0, 4)}-${cleaned.slice(4)}` : cleaned
}

/** Status of a pairing request as seen by the polling machine. */
export const Status = Schema.Literals(["pending", "approved", "denied", "expired", "consumed"]).annotate({
  identifier: "RemotePairing.Status",
})
export type Status = typeof Status.Type

export const StartInput = Schema.Struct({
  public_key: Schema.String.check(Schema.isMinLength(1), Schema.isMaxLength(4096)),
  algorithm: Algorithm,
  machine_name: MachineName,
  hostname: optional(Schema.String.check(Schema.isMaxLength(255))),
  os: optional(Schema.String.check(Schema.isMaxLength(60))),
  arch: optional(Schema.String.check(Schema.isMaxLength(60))),
  version: optional(Schema.String.check(Schema.isMaxLength(60))),
}).annotate({ identifier: "RemotePairing.StartInput" })
export interface StartInput extends Schema.Schema.Type<typeof StartInput> {}

/** `device_code` is the machine's secret; only its hash is stored server-side. */
export interface StartResult extends Schema.Schema.Type<typeof StartResult> {}
export const StartResult = Schema.Struct({
  device_code: Schema.String,
  user_code: UserCode,
  expires_at: DateTimeUtcFromMillis,
  verification_url: Schema.String,
  interval_seconds: NonNegativeInt,
}).annotate({ identifier: "RemotePairing.StartResult" })

export const PollInput = Schema.Struct({
  device_code: Schema.String,
}).annotate({ identifier: "RemotePairing.PollInput" })
export interface PollInput extends Schema.Schema.Type<typeof PollInput> {}

/**
 * What the approving account sees before it commits: enough to recognize the
 * machine (name, host, fingerprint) and nothing else.
 */
export interface Preview extends Schema.Schema.Type<typeof Preview> {}
export const Preview = Schema.Struct({
  user_code: UserCode,
  machine_name: MachineName,
  hostname: optional(Schema.String),
  os: optional(Schema.String),
  arch: optional(Schema.String),
  fingerprint: Schema.String,
  expires_at: DateTimeUtcFromMillis,
  status: Status,
}).annotate({ identifier: "RemotePairing.Preview" })

export const ApproveInput = Schema.Struct({
  user_code: UserCode,
  approve: Schema.Boolean,
}).annotate({ identifier: "RemotePairing.ApproveInput" })
export interface ApproveInput extends Schema.Schema.Type<typeof ApproveInput> {}

/** Enrollment material handed to the machine once, on the first poll after approval. */
export interface Enrollment extends Schema.Schema.Type<typeof Enrollment> {}
export const Enrollment = Schema.Struct({
  machine_id: MachineID,
  name: MachineName,
  server_public_key: Schema.String,
  generation: NonNegativeInt,
}).annotate({ identifier: "RemotePairing.Enrollment" })

export const PollResult = Schema.Union([
  Schema.Struct({ status: Schema.Literal("pending"), interval_seconds: NonNegativeInt }),
  Schema.Struct({ status: Schema.Literal("approved"), enrollment: Enrollment }),
  Schema.Struct({ status: Schema.Literal("denied") }),
  Schema.Struct({ status: Schema.Literal("expired") }),
  Schema.Struct({ status: Schema.Literal("consumed") }),
]).annotate({ identifier: "RemotePairing.PollResult" })
export type PollResult = typeof PollResult.Type
