import { Database } from "@plasma/control/db"
import { RateLimit } from "@plasma/control/ratelimit"
import { Effect } from "effect"
import { describe, expect, test } from "bun:test"
import { databaseUrl, startControlPlane, unique, withDatabase } from "./support"

/**
 * Bounded counters.
 *
 * Every bucket gets a trip and a reset. The failing call is always the real
 * `take`, so what is under test is the counter's boundary rather than the
 * test's arithmetic; the counter is seeded one short of the limit so the
 * boundary can be reached without hundreds of round trips.
 *
 * The subjects are unique per run, so these tests coexist with a database
 * other files are using.
 */

/** The buckets that matter, with the counter key each is stored under. */
const cases = [
  { name: "loginByAddress", bucket: "login:address", budget: RateLimit.loginByAddress },
  { name: "loginByEmail", bucket: "login:email", budget: RateLimit.loginByEmail },
  { name: "register", bucket: "register", budget: RateLimit.register },
  { name: "pairingStart", bucket: "pairing:start", budget: RateLimit.pairingStart },
  { name: "pairingPoll", bucket: "pairing:poll", budget: RateLimit.pairingPoll },
  { name: "challenge", bucket: "machine:challenge", budget: RateLimit.challenge },
  { name: "googleStart", bucket: "google:start", budget: RateLimit.googleStart },
  { name: "googleCallback", bucket: "google:callback", budget: RateLimit.googleCallback },
  { name: "googleExchange", bucket: "google:exchange", budget: RateLimit.googleExchange },
] as const

/** Every budget the module defines is a case, and every case names one. */
test("the bucket table covers every budget", () => {
  const inTable: string[] = cases.map((entry) => entry.name)
  const listed: string[] = Object.keys(RateLimit.budgets)
  const isBudget = (value: unknown): value is RateLimit.Budget =>
    typeof value === "object" && value !== null && "limit" in value && "windowSeconds" in value
  // Read from the namespace rather than the map, so a budget added beside the
  // others without being listed fails here instead of going untested.
  const defined: string[] = Object.entries(RateLimit)
    .filter(([, value]) => isBudget(value))
    .map(([name]) => name)
  expect(inTable.sort()).toEqual(listed.sort())
  expect(defined.sort()).toEqual(listed.sort())
})

const windowStart = (windowSeconds: number) => {
  const windowMillis = windowSeconds * 1000
  return Math.floor(Date.now() / windowMillis) * windowMillis
}

/** Puts the current window one request short of the limit. */
const seed = (db: Database.Interface, bucket: string, subject: string, windowSeconds: number, count: number) =>
  db.sql`
    INSERT INTO rate_limit (bucket, subject, window_start, count)
    VALUES (${bucket}, ${subject}, ${windowStart(windowSeconds)}, ${count})
    ON CONFLICT (bucket, subject, window_start) DO UPDATE SET count = ${count}
  `

/** Moves every window for a subject into the past, the way time would. */
const age = (db: Database.Interface, bucket: string, subject: string, windowSeconds: number) =>
  db.sql`
    UPDATE rate_limit SET window_start = window_start - ${windowSeconds * 1000}
    WHERE bucket = ${bucket} AND subject = ${subject}
  `

describe.skipIf(databaseUrl === undefined)("rate limit counters", () => {
  for (const entry of cases) {
    test(`${entry.name} trips at its limit and resets in the next window`, async () => {
      const subject = `trip-${entry.name}-${unique}`
      await withDatabase(async (db) => {
        await seed(db, entry.bucket, subject, entry.budget.windowSeconds, entry.budget.limit - 1)

        // The request that reaches the limit is allowed; the one after it is the
        // first refusal, and it names the bucket so the caller can say what was
        // throttled.
        await Effect.runPromise(RateLimit.take(db, entry.bucket, subject, entry.budget))
        const tripped = await Effect.runPromise(
          RateLimit.take(db, entry.bucket, subject, entry.budget).pipe(Effect.flip),
        )
        expect(tripped._tag).toBe("RateLimitedError")
        expect(tripped.bucket).toBe(entry.bucket)
        expect(tripped.retry_after_seconds).toBeGreaterThan(0)
        expect(tripped.retry_after_seconds).toBeLessThanOrEqual(entry.budget.windowSeconds)

        // A window later the same subject is allowed again: the counter is
        // bounded by its window, not by its history.
        await age(db, entry.bucket, subject, entry.budget.windowSeconds)
        await Effect.runPromise(RateLimit.take(db, entry.bucket, subject, entry.budget))

        await db.sql`DELETE FROM rate_limit WHERE bucket = ${entry.bucket} AND subject = ${subject}`
      })
    })
  }

  test("buckets trip independently and are keyed by subject", async () => {
    const email = `independent-${unique}@example.test`
    const address = `independent-address-${unique}`
    const otherEmail = `independent-other-${unique}@example.test`
    await withDatabase(async (db) => {
      await seed(db, "login:email", email, RateLimit.loginByEmail.windowSeconds, RateLimit.loginByEmail.limit)
      const limited = await Effect.runPromise(
        RateLimit.take(db, "login:email", email, RateLimit.loginByEmail).pipe(Effect.flip),
      )
      expect(limited._tag).toBe("RateLimitedError")

      // The same string in another bucket, and another string in the same
      // bucket, are both untouched by that limit.
      await Effect.runPromise(RateLimit.take(db, "login:address", address, RateLimit.loginByAddress))
      await Effect.runPromise(RateLimit.take(db, "login:email", otherEmail, RateLimit.loginByEmail))

      await db.sql`DELETE FROM rate_limit WHERE subject IN (${email}, ${address}, ${otherEmail})`
    })
  })
})

describe.skipIf(databaseUrl === undefined)("rate limits over HTTP", () => {
  test("the challenge endpoint reports the bucket it tripped", async () => {
    const harness = await startControlPlane()
    try {
      // The address dimension is spoofable and that is fine — a spoofed value
      // only moves the caller between buckets — so a unique forwarded address
      // gives this test its own window.
      const address = `http-bucket-${unique}`
      const challenge = () =>
        fetch(new URL("api/remote/machine/challenge", harness.base), {
          method: "POST",
          headers: { "content-type": "application/json", "x-forwarded-for": address },
          body: JSON.stringify({ public_key: "not-a-known-key", algorithm: "ed25519" }),
        })

      // The first `limit` calls pass through (and answer 404 for the unknown
      // key); the next one is the refusal the app renders.
      const allowed: number[] = []
      for (let attempt = 0; attempt < RateLimit.challenge.limit; attempt += 1) allowed.push((await challenge()).status)
      expect(allowed.every((status) => status === 404)).toBe(true)

      const refused = await challenge()
      expect(refused.status).toBe(429)
      const body = (await refused.json()) as { bucket?: string }
      expect(body.bucket).toBe("machine:challenge")
    } finally {
      await harness.stop()
    }
  })
})
