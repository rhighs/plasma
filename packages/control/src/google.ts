export * as Google from "./google.js"

import { ConflictError, UnauthorizedError } from "@supercode/protocol/errors"
import { GoogleSignInDisabledError } from "@supercode/protocol/remote/errors"
import { RemoteAccount } from "@supercode/schema/remote-account"
import { Context, Effect, Layer, Schema } from "effect"
import { createHash, createPublicKey, randomBytes, timingSafeEqual, verify } from "node:crypto"
import type { JsonWebKey } from "node:crypto"
import { Accounts } from "./accounts.js"
import type { GoogleIdentity, Issued } from "./accounts.js"
import type { ControlConfig } from "./config.js"
import { Database, ms } from "./db.js"
import { RateLimit } from "./ratelimit.js"
import { Tokens } from "./tokens.js"

/**
 * The Google leg of control-plane sign-in.
 *
 * The app never talks to Google and never holds a client secret. It asks the
 * control plane for an authorization URL, opens it in the system browser
 * (RFC 8252: an external user-agent, not an embedded webview), and receives a
 * single-use code back on its custom scheme. Only the PKCE verifier — kept in
 * the app — can redeem that code for a token pair.
 *
 * Google is used for exactly one thing: a verified email address and a stable
 * subject. The session it produces is the same `login_session` password
 * sign-in opens; there is no second kind of session.
 */

const authorizeEndpoint = "https://accounts.google.com/o/oauth2/v2/auth"
const tokenEndpoint = "https://oauth2.googleapis.com/token"
const certificateEndpoint = "https://www.googleapis.com/oauth2/v3/certs"
/** Both spellings Google uses; anything else is not Google's issuer. */
const issuers = new Set(["https://accounts.google.com", "accounts.google.com"])
const scopes = "openid email"

/** A verified Google identity, as the ID token's claims describe it. */
export interface Identity {
  readonly subject: string
  readonly email: string
  readonly emailVerified: boolean
}

/** Raised when Google's code cannot be redeemed or its ID token does not verify. */
export class GoogleVerificationError extends Schema.TaggedError<GoogleVerificationError>()(
  "ControlGoogleVerificationError",
  { message: Schema.String },
) {}

/**
 * Redeems Google's authorization code for an ID token and verifies it. The
 * one seam tests replace, so the flow's own logic runs without Google.
 */
export type Verifier = (request: {
  readonly code: string
  readonly nonce: string
}) => Effect.Effect<Identity, GoogleVerificationError>

export interface Interface {
  readonly start: (
    input: RemoteAccount.GoogleStartInput,
  ) => Effect.Effect<RemoteAccount.GoogleStartResult, GoogleSignInDisabledError>
  /** Serves the browser leg. It answers with a redirect, never with a failure. */
  readonly callback: (url: URL, address: string) => Effect.Effect<Response>
  readonly exchange: (
    input: RemoteAccount.GoogleExchangeInput,
  ) => Effect.Effect<Issued, UnauthorizedError | ConflictError | GoogleSignInDisabledError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/control/Google") {}

export function make(
  config: ControlConfig.GoogleConfig | undefined,
  options: { readonly verify?: Verifier } = {},
): Effect.Effect<Interface, never, Database.Service | Accounts.Service> {
  return Effect.gen(function* () {
    const db = yield* Database.Service
    const accounts = yield* Accounts.Service
    const now = () => Date.now()
    // Absent means the deployment has no Google client credentials at all;
    // both halves of the runtime stand or fall together.
    const runtime = config === undefined ? undefined : { config, verify: options.verify ?? verifier(config) }

    const start: Interface["start"] = (input) =>
      Effect.gen(function* () {
        if (runtime === undefined) return yield* Effect.fail(disabled())
        const state = randomBytes(32).toString("base64url")
        const nonce = randomBytes(16).toString("base64url")
        const created = now()
        const expiresAt = created + runtime.config.flowTtlSeconds * 1000
        yield* Effect.promise(
          () =>
            db.sql`
              INSERT INTO google_flow
                (state, nonce, code_challenge, redirect_uri, device_label, device_platform, created_at, expires_at)
              VALUES (
                ${state}, ${nonce}, ${input.code_challenge}, ${runtime.config.appRedirectURI},
                ${input.device?.label ?? null}, ${input.device?.platform ?? null}, ${created}, ${expiresAt}
              )
            `,
        ).pipe(Effect.orDie)

        const authorize = new URL(authorizeEndpoint)
        authorize.searchParams.set("client_id", runtime.config.clientID)
        authorize.searchParams.set("redirect_uri", runtime.config.callbackURI)
        authorize.searchParams.set("response_type", "code")
        authorize.searchParams.set("scope", scopes)
        authorize.searchParams.set("state", state)
        authorize.searchParams.set("nonce", nonce)
        // Skip Google's "continue as ..." shortcut so a browser holding a
        // personal and a work account can pick the work one.
        authorize.searchParams.set("prompt", "select_account")

        return { authorize_url: authorize.toString(), redirect_uri: runtime.config.appRedirectURI }
      })

    const selectFlow = (state: string) =>
      Effect.promise(
        () =>
          db.sql`
            SELECT state, nonce, redirect_uri, expires_at, callback_at, consumed_at
            FROM google_flow WHERE state = ${state} LIMIT 1
          ` as Promise<ReadonlyArray<FlowRow>>,
      ).pipe(Effect.orDie)

    /** Ends a flow without an exchange code; a failure must not leave it claimable. */
    const burn = (state: string, response: Response) =>
      Effect.promise(() => db.sql`UPDATE google_flow SET consumed_at = ${now()} WHERE state = ${state}`).pipe(
        Effect.orDie,
        Effect.as(response),
      )

    const callback: Interface["callback"] = (url, address) =>
      Effect.gen(function* () {
        if (runtime === undefined) return text(503, "Google sign-in is not configured on this deployment")

        const limited = yield* RateLimit.take(db, "google:callback", address, RateLimit.googleCallback).pipe(
          Effect.match({ onSuccess: () => undefined, onFailure: (error) => error }),
        )
        if (limited !== undefined) return text(429, limited.message)

        const state = url.searchParams.get("state")
        if (state === null) return text(400, "This sign-in request is missing its state")
        const flow = (yield* selectFlow(state))[0]
        if (flow === undefined) return text(400, "This sign-in request is not recognized")
        const redirect = (params: Readonly<Record<string, string>>) => redirectTo(flow.redirect_uri, params)

        const timestamp = now()
        if (flow.callback_at !== null || flow.consumed_at !== null) return redirect({ error: "state_used", state })
        if (ms(flow.expires_at) <= timestamp) return redirect({ error: "state_expired", state })

        // Claim the state before anything else can see it. The claim is what
        // makes the state single-use; only a flow that owns it may continue.
        const claimed = (yield* Effect.promise(
          () =>
            db.sql`
              UPDATE google_flow SET callback_at = ${timestamp}
              WHERE state = ${state} AND callback_at IS NULL AND consumed_at IS NULL AND expires_at > ${timestamp}
              RETURNING state
            ` as Promise<ReadonlyArray<{ state: string }>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<{ state: string }>
        if (claimed.length === 0) return redirect({ error: "state_used", state })

        // The user refused or Google returned an error; either way this flow
        // is over and must not be redeemable later. Only an explicit refusal
        // is reported as such — anything else Google said is a server error.
        const refusal = url.searchParams.get("error")
        if (refusal !== null)
          return yield* burn(
            state,
            redirect({ error: refusal === "access_denied" ? "access_denied" : "server_error", state }),
          )
        const code = url.searchParams.get("code")
        if (code === null) return yield* burn(state, redirect({ error: "invalid_request", state }))

        const identity = yield* runtime.verify({ code, nonce: flow.nonce }).pipe(
          Effect.match({ onSuccess: (identity) => identity, onFailure: () => undefined }),
        )
        if (identity === undefined) return yield* burn(state, redirect({ error: "server_error", state }))

        // An unverified Google email is a claim, not proof. Admitting one could
        // link it to — or create — an account the address's real owner later
        // cannot get back, so it is refused outright rather than granted a
        // reduced session. The domain gate fails closed for the same reason:
        // sign-in here can create accounts, so an empty allowlist denies all.
        // The two refusals are distinct codes so the app can say which gate
        // closed rather than showing one generic sentence.
        if (!identity.emailVerified) return yield* burn(state, redirect({ error: "email_unverified", state }))
        if (!allowedDomain(runtime.config.allowedDomains, identity.email))
          return yield* burn(state, redirect({ error: "domain_not_allowed", state }))

        const exchangeCode = randomBytes(32).toString("base64url")
        yield* Effect.promise(
          () =>
            db.sql`
              UPDATE google_flow
              SET exchange_code_hash = ${Tokens.hashToken(exchangeCode)},
                  google_subject = ${identity.subject},
                  google_email = ${identity.email}
              WHERE state = ${state}
            `,
        ).pipe(Effect.orDie)
        return redirect({ code: exchangeCode, state })
      })

    const exchange: Interface["exchange"] = (input) =>
      Effect.gen(function* () {
        if (runtime === undefined) return yield* Effect.fail(disabled())
        const timestamp = now()
        const flow = (yield* Effect.promise(
          () =>
            db.sql`
              UPDATE google_flow SET consumed_at = ${timestamp}
              WHERE state = ${input.state} AND callback_at IS NOT NULL AND consumed_at IS NULL AND expires_at > ${timestamp}
              RETURNING code_challenge, exchange_code_hash, google_subject, google_email, device_label, device_platform
            ` as Promise<ReadonlyArray<ExchangeRow>>,
        ).pipe(Effect.orDie)) as ReadonlyArray<ExchangeRow>
        const row = flow[0]
        if (row === undefined)
          return yield* Effect.fail(unauthorized("This sign-in request is unknown, expired, or already used"))

        // The presented code is spent whether or not it was presented
        // correctly: the claim above was taken before this check, so a guessed
        // verifier can never leave a redeemable code behind.
        const codeMatches =
          row.exchange_code_hash !== null && Tokens.sameHash(row.exchange_code_hash, Tokens.hashToken(input.code))
        const verifierMatches = sameValue(row.code_challenge, challengeOf(input.code_verifier))
        if (!codeMatches || !verifierMatches)
          return yield* Effect.fail(unauthorized("The sign-in code does not match this request"))
        if (row.google_subject === null || row.google_email === null)
          return yield* Effect.fail(unauthorized("This sign-in request has no verified identity"))

        return yield* accounts.loginWithGoogle(
          { subject: row.google_subject, email: row.google_email },
          deviceOf(row),
        )
      })

    return { start, callback, exchange } satisfies Interface
  })
}

export function layer(config: ControlConfig.GoogleConfig | undefined, options: { readonly verify?: Verifier } = {}) {
  return Layer.effect(Service, make(config, options))
}

// ---------------------------------------------------------------------------
// The production verifier
// ---------------------------------------------------------------------------

/**
 * Exchanges the code at Google's token endpoint and verifies the returned ID
 * token against Google's published keys. Nothing is trusted from the token
 * itself: the signature is checked with the key the token names, and the
 * issuer, audience, expiry and flow nonce must all match.
 */
export function verifier(
  config: ControlConfig.GoogleConfig,
  fetchImpl: typeof globalThis.fetch = fetch,
): Verifier {
  const certificates = certificateCache(fetchImpl)
  return (request) =>
    Effect.gen(function* () {
      const response = yield* Effect.tryPromise({
        try: () =>
          fetchImpl(tokenEndpoint, {
            method: "POST",
            headers: { "content-type": "application/x-www-form-urlencoded" },
            body: new URLSearchParams({
              code: request.code,
              client_id: config.clientID,
              client_secret: config.clientSecret,
              redirect_uri: config.callbackURI,
              grant_type: "authorization_code",
            }).toString(),
          }),
        catch: () => new GoogleVerificationError({ message: "Google's token endpoint is unreachable" }),
      })
      if (!response.ok)
        return yield* Effect.fail(new GoogleVerificationError({ message: "Google refused the authorization code" }))
      const body = yield* Effect.tryPromise({
        try: () => response.json() as Promise<unknown>,
        catch: () => new GoogleVerificationError({ message: "Google's token response was not JSON" }),
      })
      const idToken = (body as { id_token?: unknown } | null)?.id_token
      if (typeof idToken !== "string")
        return yield* Effect.fail(new GoogleVerificationError({ message: "Google's token response had no ID token" }))
      return yield* decodeIdToken(idToken, {
        clientID: config.clientID,
        nonce: request.nonce,
        now: Date.now(),
        key: certificates,
      })
    })
}

function decodeIdToken(
  token: string,
  options: {
    readonly clientID: string
    readonly nonce: string
    readonly now: number
    readonly key: (kid: string) => Effect.Effect<JsonWebKey, GoogleVerificationError>
  },
): Effect.Effect<Identity, GoogleVerificationError> {
  return Effect.gen(function* () {
    const parts = token.split(".")
    if (parts.length !== 3) return yield* refuse("The ID token is not a compact JWS")
    const [encodedHeader, encodedPayload, encodedSignature] = parts as [string, string, string]

    const header = yield* decodeJson(encodedHeader, "header")
    // RS256 only: accepting "none" (or a symmetric algorithm) would let anyone
    // mint an identity, which is the whole failure this verification exists to
    // prevent.
    if (header.alg !== "RS256" || typeof header.kid !== "string")
      return yield* refuse("The ID token is not signed with Google's algorithm")

    const signature = Buffer.from(encodedSignature, "base64url")
    const key = yield* options.key(header.kid)
    const publicKey = yield* Effect.try({
      try: () => createPublicKey({ key, format: "jwk" }),
      catch: () => new GoogleVerificationError({ message: "Google's signing key could not be read" }),
    })
    const signed = verify("RSA-SHA256", Buffer.from(`${encodedHeader}.${encodedPayload}`), publicKey, signature)
    if (!signed) return yield* refuse("The ID token's signature does not verify")

    const payload = yield* decodeJson(encodedPayload, "payload")
    if (typeof payload.iss !== "string" || !issuers.has(payload.iss))
      return yield* refuse("The ID token was not issued by Google")
    if (!audienceMatches(payload.aud, options.clientID))
      return yield* refuse("The ID token was issued for a different client")
    if (typeof payload.exp !== "number" || payload.exp * 1000 <= options.now)
      return yield* refuse("The ID token has expired")
    if (payload.nonce !== options.nonce) return yield* refuse("The ID token does not belong to this sign-in")
    if (typeof payload.sub !== "string" || payload.sub === "")
      return yield* refuse("The ID token has no subject")
    if (typeof payload.email !== "string" || payload.email === "")
      return yield* refuse("The ID token has no email address")

    return {
      subject: payload.sub,
      email: payload.email,
      emailVerified: payload.email_verified === true,
    }
  })
}

/**
 * Google rotates signing keys. The cache lives for the response's max-age
 * (capped), and an unknown key id forces one refetch so a rotation is picked
 * up without restarting anything.
 */
function certificateCache(fetchImpl: typeof globalThis.fetch) {
  let cached: { readonly fetched: number; readonly maxAge: number; readonly keys: Map<string, JsonWebKey> } | undefined
  return (kid: string): Effect.Effect<JsonWebKey, GoogleVerificationError> =>
    Effect.gen(function* () {
      const current = cached
      if (current !== undefined && Date.now() - current.fetched < current.maxAge * 1000) {
        const hit = current.keys.get(kid)
        if (hit !== undefined) return hit
      }
      const response = yield* Effect.tryPromise({
        try: () => fetchImpl(certificateEndpoint),
        catch: () => new GoogleVerificationError({ message: "Google's signing keys are unreachable" }),
      })
      if (!response.ok)
        return yield* Effect.fail(new GoogleVerificationError({ message: "Google's signing keys could not be read" }))
      const body = yield* Effect.tryPromise({
        try: () => response.json() as Promise<unknown>,
        catch: () => new GoogleVerificationError({ message: "Google's signing keys were not JSON" }),
      })
      const entries = (body as { keys?: unknown } | null)?.keys
      if (!Array.isArray(entries))
        return yield* Effect.fail(new GoogleVerificationError({ message: "Google's signing keys were not JSON" }))
      const keys = new Map<string, JsonWebKey>()
      for (const entry of entries) {
        if (typeof entry === "object" && entry !== null && typeof (entry as { kid?: unknown }).kid === "string")
          keys.set((entry as { kid: string }).kid, entry as JsonWebKey)
      }
      cached = { fetched: Date.now(), maxAge: cacheMaxAge(response.headers.get("cache-control")), keys }
      const hit = keys.get(kid)
      if (hit === undefined)
        return yield* Effect.fail(new GoogleVerificationError({ message: "Google published no key for this ID token" }))
      return hit
    })
}

function cacheMaxAge(cacheControl: string | null): number {
  const match = cacheControl?.match(/max-age=(\d+)/)
  const seconds = match == null ? undefined : Number(match[1])
  if (seconds === undefined || !Number.isSafeInteger(seconds) || seconds <= 0) return 300
  return Math.min(seconds, 86_400)
}

const refuse = (message: string) => Effect.fail(new GoogleVerificationError({ message }))

const decodeJson = (
  part: string,
  what: string,
): Effect.Effect<Record<string, unknown>, GoogleVerificationError> =>
  Effect.try({
    try: () => {
      const value = JSON.parse(Buffer.from(part, "base64url").toString("utf8")) as unknown
      if (typeof value !== "object" || value === null || Array.isArray(value)) throw new Error(what)
      return value as Record<string, unknown>
    },
    catch: () => new GoogleVerificationError({ message: `The ID token's ${what} is not a JSON object` }),
  })

const audienceMatches = (audience: unknown, clientID: string): boolean =>
  audience === clientID || (Array.isArray(audience) && audience.includes(clientID))

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

interface FlowRow {
  readonly state: string
  readonly nonce: string
  readonly redirect_uri: string
  readonly expires_at: unknown
  readonly callback_at: unknown
  readonly consumed_at: unknown
}

interface ExchangeRow {
  readonly code_challenge: string
  readonly exchange_code_hash: string | null
  readonly google_subject: string | null
  readonly google_email: string | null
  readonly device_label: string | null
  readonly device_platform: string | null
}

const unauthorized = (message: string) => new UnauthorizedError({ message })

const disabled = () => new GoogleSignInDisabledError({ message: "Google sign-in is not configured on this deployment" })

/** The S256 challenge a verifier hashes to; "plain" is never accepted. */
export const challengeOf = (verifier: string): string =>
  createHash("sha256").update(verifier, "utf8").digest("base64url")

const sameValue = (left: string, right: string) => {
  const a = Buffer.from(left, "utf8")
  const b = Buffer.from(right, "utf8")
  return a.length === b.length && timingSafeEqual(a, b)
}

/**
 * True when `email`'s domain is on the allowlist. An empty list denies
 * everyone: Google sign-in can create accounts, so forgetting one environment
 * variable must not hand the internet a member account. Matched on the part
 * after the last `@`, because the local part may legally contain one.
 */
const allowedDomain = (domains: ReadonlyArray<string>, email: string) => {
  if (domains.length === 0) return false
  const at = email.lastIndexOf("@")
  if (at < 0) return false
  const domain = email
    .slice(at + 1)
    .trim()
    .toLowerCase()
  return domain.length > 0 && domains.includes(domain)
}

const deviceOf = (row: ExchangeRow): RemoteAccount.Device | undefined => {
  if (row.device_label === null && row.device_platform === null) return undefined
  return {
    ...(row.device_label === null ? {} : { label: row.device_label }),
    ...(row.device_platform === null ? {} : { platform: row.device_platform }),
  }
}

/** The answer the system browser follows into the app's custom scheme. */
const redirectTo = (uri: string, params: Readonly<Record<string, string>>) => {
  const target = new URL(uri)
  for (const [name, value] of Object.entries(params)) target.searchParams.set(name, value)
  return new Response(null, { status: 302, headers: { location: target.toString(), "cache-control": "no-store" } })
}

const text = (status: number, message: string) =>
  new Response(message, {
    status,
    headers: { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store" },
  })
