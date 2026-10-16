import { ControlConfig } from "@supercode/control/config"
import { Effect } from "effect"
import { expect, test } from "bun:test"

/**
 * Configuration is environment-only and validated at boot. The Google pair is
 * the case worth pinning: half-configured is a refusal rather than a silently
 * disabled button, and an empty app redirect — what Compose passes for an
 * unset variable — still lands on the default scheme.
 */

const base = {
  DATABASE_URL: "postgres://localhost/test",
  PUBLIC_BASE_URL: "https://remote.test",
  SESSION_SECRET: "test-secret-that-is-long-enough-for-the-check",
}

const loaded = (env: Record<string, string | undefined>) => Effect.runPromise(ControlConfig.load(env))

test("a half-configured Google client refuses to load", async () => {
  const failed = await Effect.runPromise(
    ControlConfig.load({ ...base, AUTH_GOOGLE_ID: "id.apps.googleusercontent.com" }).pipe(Effect.flip),
  )
  expect(failed._tag).toBe("ControlConfigError")
  expect(failed.variables).toEqual(["AUTH_GOOGLE_ID", "AUTH_GOOGLE_SECRET"])
})

test("Google sign-in is off when neither credential is set", async () => {
  const info = await loaded({ ...base })
  expect(info.google).toBeUndefined()
})

test("an empty app redirect falls back to the supercode scheme", async () => {
  const info = await loaded({
    ...base,
    AUTH_GOOGLE_ID: "id.apps.googleusercontent.com",
    AUTH_GOOGLE_SECRET: "secret",
    GOOGLE_APP_REDIRECT_URI: "",
  })
  expect(info.google?.appRedirectURI).toBe("supercode://remote/google")
  expect(info.google?.callbackURI).toBe("https://remote.test/api/remote/account/google/callback")
  // No domains is the fail-closed default; the flow refuses every account.
  expect(info.google?.allowedDomains).toEqual([])
})
