export * as RemoteAccount from "./remote-account.js"

import { Schema } from "effect"
import { ascending } from "./identifier.js"
import { DateTimeUtcFromMillis, optional, statics } from "./schema.js"

/**
 * Account identity for the remote control plane. Deliberately separate from the
 * legacy `account` tables, which are upstream hosted-console remnants with no
 * runtime consumer.
 */
export const ID = Schema.String.check(Schema.isStartsWith("acct_")).pipe(
  Schema.brand("RemoteAccount.ID"),
  statics((schema) => ({ create: () => schema.make("acct_" + ascending()) })),
)
export type ID = typeof ID.Type

export const Email = Schema.String.check(Schema.isPattern(/^[^@\s]+@[^@\s]+\.[^@\s]+$/)).pipe(
  Schema.brand("RemoteAccount.Email"),
)
export type Email = typeof Email.Type

export const LoginSessionID = Schema.String.check(Schema.isStartsWith("ls_")).pipe(
  Schema.brand("RemoteAccount.LoginSessionID"),
  statics((schema) => ({ create: () => schema.make("ls_" + ascending()) })),
)
export type LoginSessionID = typeof LoginSessionID.Type

/** Minimum viable password policy: length only, enforced by the control plane. */
export const Password = Schema.String.check(Schema.isMinLength(12), Schema.isMaxLength(1024))
export type Password = typeof Password.Type

/** Client-side label for a login session, used to show and revoke individual devices. */
export const Device = Schema.Struct({
  label: optional(Schema.String.check(Schema.isMaxLength(120))),
  platform: optional(Schema.String.check(Schema.isMaxLength(60))),
}).annotate({ identifier: "RemoteAccount.Device" })
export interface Device extends Schema.Schema.Type<typeof Device> {}

export interface Info extends Schema.Schema.Type<typeof Info> {}
export const Info = Schema.Struct({
  id: ID,
  email: Email,
  created: DateTimeUtcFromMillis,
}).annotate({ identifier: "RemoteAccount.Info" })

export interface LoginSessionInfo extends Schema.Schema.Type<typeof LoginSessionInfo> {}
export const LoginSessionInfo = Schema.Struct({
  id: LoginSessionID,
  label: optional(Schema.String),
  platform: optional(Schema.String),
  created: DateTimeUtcFromMillis,
  last_used: DateTimeUtcFromMillis,
  expires: DateTimeUtcFromMillis,
}).annotate({ identifier: "RemoteAccount.LoginSessionInfo" })

/**
 * Access token is short-lived and carries no refresh capability; the refresh
 * token is rotating and single-use.
 */
export interface Tokens extends Schema.Schema.Type<typeof Tokens> {}
export const Tokens = Schema.Struct({
  access: Schema.String,
  access_expires_at: DateTimeUtcFromMillis,
  refresh: Schema.String,
  refresh_expires_at: DateTimeUtcFromMillis,
}).annotate({ identifier: "RemoteAccount.Tokens" })

export const RegisterInput = Schema.Struct({
  email: Email,
  password: Password,
  device: optional(Device),
}).annotate({ identifier: "RemoteAccount.RegisterInput" })
export interface RegisterInput extends Schema.Schema.Type<typeof RegisterInput> {}

export const LoginInput = Schema.Struct({
  email: Email,
  password: Schema.String,
  device: optional(Device),
}).annotate({ identifier: "RemoteAccount.LoginInput" })
export interface LoginInput extends Schema.Schema.Type<typeof LoginInput> {}

export const RefreshInput = Schema.Struct({
  refresh: Schema.String,
}).annotate({ identifier: "RemoteAccount.RefreshInput" })
export interface RefreshInput extends Schema.Schema.Type<typeof RefreshInput> {}

/**
 * PKCE (RFC 7636) binding for native Google sign-in.
 *
 * The app keeps the verifier and sends only its SHA-256 challenge; the code
 * that comes back through the system browser is useless without the verifier,
 * which is what makes a custom-scheme redirect safe.
 */
export const CodeChallenge = Schema.String.check(Schema.isPattern(/^[A-Za-z0-9_-]{43}$/)).pipe(
  Schema.brand("RemoteAccount.CodeChallenge"),
)
export type CodeChallenge = typeof CodeChallenge.Type

export const CodeVerifier = Schema.String.check(
  Schema.isMinLength(43),
  Schema.isMaxLength(128),
  Schema.isPattern(/^[A-Za-z0-9._~-]+$/),
).pipe(Schema.brand("RemoteAccount.CodeVerifier"))
export type CodeVerifier = typeof CodeVerifier.Type

/** An opaque single-use value this service minted (state, handoff code). */
const SingleUse = Schema.String.check(Schema.isPattern(/^[A-Za-z0-9_-]{16,200}$/))

export const GoogleStartInput = Schema.Struct({
  code_challenge: CodeChallenge,
  // Only S256 is accepted; `plain` would defeat the point of the handoff.
  code_challenge_method: Schema.Literal("S256"),
  device: optional(Device),
}).annotate({ identifier: "RemoteAccount.GoogleStartInput" })
export interface GoogleStartInput extends Schema.Schema.Type<typeof GoogleStartInput> {}

export const GoogleStartResult = Schema.Struct({
  /** The Google authorization URL to open in the system browser. */
  authorize_url: Schema.String,
  /** The custom-scheme URL the app must watch for; Google never sees it. */
  redirect_uri: Schema.String,
}).annotate({ identifier: "RemoteAccount.GoogleStartResult" })
export interface GoogleStartResult extends Schema.Schema.Type<typeof GoogleStartResult> {}

export const GoogleExchangeInput = Schema.Struct({
  state: SingleUse,
  code: SingleUse,
  code_verifier: CodeVerifier,
}).annotate({ identifier: "RemoteAccount.GoogleExchangeInput" })
export interface GoogleExchangeInput extends Schema.Schema.Type<typeof GoogleExchangeInput> {}

export const RegisterResult = Schema.Struct({
  account: Info,
  tokens: Tokens,
}).annotate({ identifier: "RemoteAccount.RegisterResult" })
export interface RegisterResult extends Schema.Schema.Type<typeof RegisterResult> {}
