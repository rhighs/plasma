import type { ControlConfig } from "@supercode/control/config"
import { Google } from "@supercode/control/google"
import { Effect } from "effect"
import { describe, expect, test } from "bun:test"
import { createSign, generateKeyPairSync, type KeyObject } from "node:crypto"

/**
 * ID-token verification, against a locally minted RS256 token and a locally
 * served key set. Nothing here contacts Google: the point is that the verifier
 * refuses anything that is not signed by the key the token names, issued by
 * Google, addressed to this client, unexpired and bound to the flow's nonce.
 *
 * The flow tests inject a verifier; these tests are what stands behind the
 * injected one on a real deployment.
 */

const keys = generateKeyPairSync("rsa", { modulusLength: 2048 })
const otherKeys = generateKeyPairSync("rsa", { modulusLength: 2048 })
const clientID = "test-client-id.apps.googleusercontent.com"
const nonce = "flow-nonce"

const config: ControlConfig.GoogleConfig = {
  clientID,
  clientSecret: "test-client-secret",
  allowedDomains: ["example.test"],
  flowTtlSeconds: 600,
  appRedirectURI: "supercode://remote/google",
  callbackURI: "https://remote.test/api/remote/account/google/callback",
}

const encoded = (value: unknown) => Buffer.from(JSON.stringify(value)).toString("base64url")

const mint = (
  claims: Readonly<Record<string, unknown>>,
  options: { readonly key?: KeyObject; readonly kid?: string; readonly algorithm?: string } = {},
) => {
  const header = { alg: options.algorithm ?? "RS256", kid: options.kid ?? "test-key", typ: "JWT" }
  const signingInput = `${encoded(header)}.${encoded(claims)}`
  const signature =
    options.algorithm === "none"
      ? ""
      : createSign("RSA-SHA256")
          .update(signingInput)
          .sign(options.key ?? keys.privateKey)
          .toString("base64url")
  return `${signingInput}.${signature}`
}

const claims = (overrides: Readonly<Record<string, unknown>> = {}) => ({
  iss: "https://accounts.google.com",
  aud: clientID,
  sub: "google-subject-1",
  email: "person@example.test",
  email_verified: true,
  nonce,
  exp: Math.floor(Date.now() / 1000) + 3600,
  ...overrides,
})

/**
 * A fetch that plays both Google endpoints. The token endpoint answers with
 * `idToken` (or without one), and the certificate endpoint serves the public
 * half of the key the token was minted with.
 */
const serving = (idToken: string | undefined) =>
  Object.assign(
    async (input: string | URL | Request) => {
      const url = String(input)
      if (url.includes("/token"))
        return new Response(JSON.stringify(idToken === undefined ? {} : { id_token: idToken }), {
          status: 200,
          headers: { "content-type": "application/json" },
        })
      return new Response(
        JSON.stringify({
          keys: [{ ...keys.publicKey.export({ format: "jwk" }), kid: "test-key", alg: "RS256", use: "sig" }],
        }),
        { status: 200, headers: { "content-type": "application/json", "cache-control": "max-age=300" } },
      )
    },
    { preconnect: globalThis.fetch.preconnect },
  )

const verify = (token: string, expectedNonce = nonce) =>
  Effect.runPromise(Google.verifier(config, serving(token))({ code: "google-code", nonce: expectedNonce }))

const refusal = (token: string, expectedNonce = nonce) =>
  Effect.runPromise(
    Google.verifier(config, serving(token))({ code: "google-code", nonce: expectedNonce }).pipe(Effect.flip),
  )

describe("Google ID token verification", () => {
  test("turns a well-formed token into an identity", async () => {
    const identity = await verify(mint(claims({ nonce })))
    expect(identity).toEqual({ subject: "google-subject-1", email: "person@example.test", emailVerified: true })
  })

  test("reports an unverified email instead of admitting it", async () => {
    // The verifier reports the claim; refusing unverified identities is the
    // sign-in flow's admission gate, tested with the flow.
    const identity = await verify(mint(claims({ email_verified: false })))
    expect(identity.emailVerified).toBe(false)
  })

  test("refuses a token addressed to another client", async () => {
    const failed = await refusal(mint(claims({ aud: "someone-else.apps.googleusercontent.com" })))
    expect(failed._tag).toBe("ControlGoogleVerificationError")
  })

  test("refuses a token from another issuer", async () => {
    const failed = await refusal(mint(claims({ iss: "https://accounts.evil.test" })))
    expect(failed._tag).toBe("ControlGoogleVerificationError")
  })

  test("refuses an expired token", async () => {
    const failed = await refusal(mint(claims({ exp: Math.floor(Date.now() / 1000) - 60 })))
    expect(failed._tag).toBe("ControlGoogleVerificationError")
  })

  test("refuses a token signed by an unknown key", async () => {
    const failed = await refusal(mint(claims(), { key: otherKeys.privateKey }))
    expect(failed._tag).toBe("ControlGoogleVerificationError")
  })

  test("refuses an unsigned token", async () => {
    // The classic JWT failure: alg "none" claims its own signature is not
    // needed. RS256-only is what makes that claim worthless.
    const failed = await refusal(mint(claims(), { algorithm: "none" }))
    expect(failed._tag).toBe("ControlGoogleVerificationError")
  })

  test("refuses a token bound to another nonce", async () => {
    const failed = await refusal(mint(claims()), "a-different-nonce")
    expect(failed._tag).toBe("ControlGoogleVerificationError")
  })

  test("refuses a response with no ID token", async () => {
    const failed = await Effect.runPromise(
      Google.verifier(config, serving(undefined))({ code: "google-code", nonce }).pipe(Effect.flip),
    )
    expect(failed._tag).toBe("ControlGoogleVerificationError")
  })
})
