import { googleCallbackPath } from "@supercode/control/config"
import { Google } from "@supercode/control/google"
import { Effect } from "effect"
import { describe, expect, test } from "bun:test"
import { createHash, randomBytes } from "node:crypto"
import { databaseUrl, register, request, settings, startControlPlane, unique, withDatabase } from "./support"

/**
 * Google sign-in through the real HTTP surface.
 *
 * The Google side is the one seam: every test injects a verifier, so what runs
 * here is the control plane's own state machine — single-use state, PKCE
 * binding, expiry, account linking — and not Google's API.
 */

const identityFor = (email: string, options: { readonly verified?: boolean } = {}): Google.Identity => ({
  subject: `google-subject-${unique}-${email}`,
  email,
  emailVerified: options.verified ?? true,
})

/** A verifier that answers with one fixed identity. */
const accepting = (identity: Google.Identity): Google.Verifier => () => Effect.succeed(identity)

const pkce = () => {
  const verifier = randomBytes(32).toString("base64url")
  return { verifier, challenge: createHash("sha256").update(verifier).digest("base64url") }
}

const startGoogle = async (
  base: string,
  challenge: string,
  device?: { readonly label: string; readonly platform: string },
) => {
  const started = await request<{ authorize_url: string; redirect_uri: string }>(
    base,
    "/api/remote/account/google/start",
    {
      method: "POST",
      body: JSON.stringify({
        code_challenge: challenge,
        code_challenge_method: "S256",
        ...(device === undefined ? {} : { device }),
      }),
    },
  )
  if (started.status !== 200) throw new Error(`google.start failed (${started.status}): ${JSON.stringify(started.body)}`)
  const authorize = new URL(started.body.authorize_url)
  const state = authorize.searchParams.get("state")
  if (state === null) throw new Error("google.start returned no state")
  return { authorize, state, redirectURI: started.body.redirect_uri }
}

/** Follows the browser leg the way Google would, without following its redirect. */
const finishGoogle = async (base: string, query: Readonly<Record<string, string>>) => {
  const url = new URL(googleCallbackPath, base)
  for (const [name, value] of Object.entries(query)) url.searchParams.set(name, value)
  const response = await fetch(url, { redirect: "manual" })
  const location = response.headers.get("location")
  return {
    status: response.status,
    location,
    params: location === null ? new URLSearchParams() : new URL(location).searchParams,
  }
}

const exchange = (base: string, body: Readonly<Record<string, string>>) =>
  request<{
    account: { id: string; email: string }
    tokens: { access: string; refresh: string }
  }>(base, "/api/remote/account/google/exchange", { method: "POST", body: JSON.stringify(body) })

describe.skipIf(databaseUrl === undefined)("google sign-in", () => {
  test("a verified identity opens the same login session password sign-in does", async () => {
    const email = `google-${unique}@example.test`
    const harness = await startControlPlane({ google: { verify: accepting(identityFor(email)) } })
    try {
      const { challenge, verifier } = pkce()
      const started = await startGoogle(harness.base, challenge, { label: "Pixel 9", platform: "android" })

      // The app opens this URL in the system browser; Google returns to this
      // deployment's callback, never to the app's scheme directly.
      expect(started.authorize.origin).toBe("https://accounts.google.com")
      expect(started.authorize.searchParams.get("redirect_uri")).toBe(
        `${settings.publicBaseUrl}${googleCallbackPath}`,
      )
      expect(started.authorize.searchParams.get("scope")).toBe("openid email")
      expect(started.redirectURI).toBe("supercode://remote/google")

      const callback = await finishGoogle(harness.base, { state: started.state, code: "google-code" })
      expect(callback.status).toBe(302)
      expect(callback.location?.startsWith("supercode://remote/google?")).toBe(true)
      expect(callback.params.get("state")).toBe(started.state)
      const code = callback.params.get("code")
      if (code === null) throw new Error("the callback returned no code")

      const exchanged = await exchange(harness.base, {
        state: started.state,
        code,
        code_verifier: verifier,
      })
      expect(exchanged.status).toBe(200)
      expect(exchanged.body.account.email).toBe(email)

      const me = await request<{ email: string }>(harness.base, "/api/remote/account/me", {
        access: exchanged.body.tokens.access,
      })
      expect(me.status).toBe(200)

      // It is a real login session, not a parallel session kind: the refresh
      // half rotates, and the device appears in the list.
      const refreshed = await request<{ tokens: { access: string } }>(harness.base, "/api/remote/account/refresh", {
        method: "POST",
        body: JSON.stringify({ refresh: exchanged.body.tokens.refresh }),
      })
      expect(refreshed.status).toBe(200)
      const listed = await request<{ data: ReadonlyArray<{ label?: string; platform?: string }> }>(
        harness.base,
        "/api/remote/account/session",
        { access: refreshed.body.tokens.access },
      )
      expect(listed.body.data[0]).toMatchObject({ label: "Pixel 9", platform: "android" })

      // The state is single-use: replaying the callback mints no second code.
      const replay = await finishGoogle(harness.base, { state: started.state, code: "google-code" })
      expect(replay.status).toBe(302)
      expect(replay.params.get("code")).toBeNull()
      expect(replay.params.get("error")).toBe("state_used")

      // The handoff code is single-use too.
      const again = await exchange(harness.base, { state: started.state, code, code_verifier: verifier })
      expect(again.status).toBe(401)
    } finally {
      await harness.stop()
    }
  })

  test("an expired state is refused and cannot be exchanged", async () => {
    const email = `google-expired-${unique}@example.test`
    const harness = await startControlPlane({ google: { verify: accepting(identityFor(email)) } })
    try {
      const { challenge, verifier } = pkce()
      const started = await startGoogle(harness.base, challenge)
      await withDatabase(
        (db) => db.sql`UPDATE google_flow SET expires_at = ${Date.now() - 1000} WHERE state = ${started.state}`,
      )

      const expired = await finishGoogle(harness.base, { state: started.state, code: "google-code" })
      expect(expired.params.get("error")).toBe("state_expired")
      expect(expired.params.get("code")).toBeNull()

      const exchanged = await exchange(harness.base, {
        state: started.state,
        code: "never-minted-code",
        code_verifier: verifier,
      })
      expect(exchanged.status).toBe(401)
      const rows = await withDatabase(
        (db) => db.sql`SELECT id FROM account WHERE email_lower = ${email}` as Promise<ReadonlyArray<{ id: string }>>,
      )
      expect(rows).toHaveLength(0)
    } finally {
      await harness.stop()
    }
  })

  test("a mismatched PKCE verifier is refused and spends the code", async () => {
    const email = `google-pkce-${unique}@example.test`
    const harness = await startControlPlane({ google: { verify: accepting(identityFor(email)) } })
    try {
      const { challenge, verifier } = pkce()
      const started = await startGoogle(harness.base, challenge)
      const callback = await finishGoogle(harness.base, { state: started.state, code: "google-code" })
      const code = callback.params.get("code")
      if (code === null) throw new Error("the callback returned no code")

      const refused = await exchange(harness.base, {
        state: started.state,
        code,
        code_verifier: pkce().verifier,
      })
      expect(refused.status).toBe(401)

      // The claim is taken before the verifier is checked: a code that was
      // presented is spent, so nothing is left behind for a correct retry.
      const after = await exchange(harness.base, { state: started.state, code, code_verifier: verifier })
      expect(after.status).toBe(401)

      // No account and no session were created by the attempts.
      const accounts = await withDatabase(
        (db) => db.sql`SELECT id FROM account WHERE email_lower = ${email}` as Promise<ReadonlyArray<{ id: string }>>,
      )
      expect(accounts).toHaveLength(0)
    } finally {
      await harness.stop()
    }
  })

  test("a Google identity links to the account with the same email instead of duplicating it", async () => {
    const subject = `google-subject-link-${unique}`
    let email = ""
    const harness = await startControlPlane({
      google: { verify: () => Effect.succeed({ subject, email, emailVerified: true }) },
    })
    try {
      const account = await register(harness.base, "google-link")
      email = account.email

      const { challenge, verifier } = pkce()
      const started = await startGoogle(harness.base, challenge)
      const callback = await finishGoogle(harness.base, { state: started.state, code: "google-code" })
      const code = callback.params.get("code")
      if (code === null) throw new Error("the callback returned no code")

      const exchanged = await exchange(harness.base, { state: started.state, code, code_verifier: verifier })
      expect(exchanged.status).toBe(200)
      expect(exchanged.body.account.id).toBe(account.id)

      // One row for the address, now carrying the Google subject.
      const rows = await withDatabase(
        (db) =>
          db.sql`SELECT id, google_subject FROM account WHERE email_lower = ${account.email}` as Promise<
            ReadonlyArray<{ id: string; google_subject: string | null }>
          >,
      )
      expect(rows).toHaveLength(1)
      expect(rows[0]).toMatchObject({ id: account.id, google_subject: subject })

      // Linking added an identity; it did not replace the password one.
      const password = await request(harness.base, "/api/remote/account/login", {
        method: "POST",
        body: JSON.stringify({ email: account.email, password: "correct horse battery" }),
      })
      expect(password.status).toBe(200)

      const linked = await withDatabase(
        (db) =>
          db.sql`SELECT action FROM audit_event WHERE target = ${account.id} AND action = 'account.google_link'` as Promise<
            ReadonlyArray<{ action: string }>
          >,
      )
      expect(linked).toHaveLength(1)
    } finally {
      await harness.stop()
    }
  })

  test("an unverified Google email cannot take over a password account", async () => {
    const subject = `google-subject-unverified-${unique}`
    let email = ""
    const harness = await startControlPlane({
      google: { verify: () => Effect.succeed({ subject, email, emailVerified: false }) },
    })
    try {
      const account = await register(harness.base, "google-unverified")
      email = account.email

      const { challenge } = pkce()
      const started = await startGoogle(harness.base, challenge)
      const callback = await finishGoogle(harness.base, { state: started.state, code: "google-code" })
      expect(callback.params.get("error")).toBe("email_unverified")
      expect(callback.params.get("code")).toBeNull()

      // The account is untouched, and its password still works.
      const rows = await withDatabase(
        (db) =>
          db.sql`SELECT id, google_subject FROM account WHERE email_lower = ${account.email}` as Promise<
            ReadonlyArray<{ id: string; google_subject: string | null }>
          >,
      )
      expect(rows).toHaveLength(1)
      expect(rows[0]).toMatchObject({ id: account.id, google_subject: null })
      const password = await request(harness.base, "/api/remote/account/login", {
        method: "POST",
        body: JSON.stringify({ email: account.email, password: "correct horse battery" }),
      })
      expect(password.status).toBe(200)

      // The refused state is burned, so the callback cannot be replayed.
      const replay = await finishGoogle(harness.base, { state: started.state, code: "google-code" })
      expect(replay.params.get("error")).toBe("state_used")
    } finally {
      await harness.stop()
    }
  })

  test("an identity outside the allowed domains is refused and creates no account", async () => {
    const email = `google-${unique}@not-allowed.test`
    const harness = await startControlPlane({
      google: { verify: accepting(identityFor(email)), allowedDomains: ["example.test"] },
    })
    try {
      const { challenge } = pkce()
      const started = await startGoogle(harness.base, challenge)
      const callback = await finishGoogle(harness.base, { state: started.state, code: "google-code" })
      expect(callback.params.get("error")).toBe("domain_not_allowed")

      const rows = await withDatabase(
        (db) => db.sql`SELECT id FROM account WHERE email_lower = ${email}` as Promise<ReadonlyArray<{ id: string }>>,
      )
      expect(rows).toHaveLength(0)
    } finally {
      await harness.stop()
    }
  })

  test("sign-in is unavailable when the deployment has no Google credentials", async () => {
    const harness = await startControlPlane()
    try {
      const { challenge } = pkce()
      const started = await request(harness.base, "/api/remote/account/google/start", {
        method: "POST",
        body: JSON.stringify({ code_challenge: challenge, code_challenge_method: "S256" }),
      })
      expect(started.status).toBe(503)

      const unknown = await finishGoogle(harness.base, {
        state: randomBytes(32).toString("base64url"),
        code: "google-code",
      })
      expect(unknown.status).toBe(503)
    } finally {
      await harness.stop()
    }
  })
})
