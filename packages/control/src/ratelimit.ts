export * as RateLimit from "./ratelimit.js"

import { RateLimitedError } from "@supercode/protocol/remote/errors"
import { Effect } from "effect"
import { Database } from "./db.js"

/**
 * Fixed-window counters in Postgres.
 *
 * Deliberately boring: the buckets that matter (login, registration, pairing
 * start, challenge issuance) are all low-volume, and a shared counter is
 * correct across restarts and across more than one replica. A hot in-memory
 * limiter would be faster and wrong the moment a second instance exists.
 */
export interface Budget {
  readonly limit: number
  readonly windowSeconds: number
}

export const loginByAddress: Budget = { limit: 30, windowSeconds: 300 }
export const loginByEmail: Budget = { limit: 10, windowSeconds: 300 }
export const register: Budget = { limit: 20, windowSeconds: 3600 }
export const pairingStart: Budget = { limit: 60, windowSeconds: 600 }
export const pairingPoll: Budget = { limit: 300, windowSeconds: 600 }
export const challenge: Budget = { limit: 120, windowSeconds: 600 }
export const googleStart: Budget = { limit: 30, windowSeconds: 600 }
export const googleCallback: Budget = { limit: 120, windowSeconds: 600 }
export const googleExchange: Budget = { limit: 60, windowSeconds: 600 }

/**
 * Every bucket in one place. The handlers take from these budgets and the
 * trip/reset tests iterate this record, so a new bucket cannot be added to the
 * code without a case in the table.
 */
export const budgets = {
  loginByAddress,
  loginByEmail,
  register,
  pairingStart,
  pairingPoll,
  challenge,
  googleStart,
  googleCallback,
  googleExchange,
} as const

export const take = (
  db: Database.Interface,
  bucket: string,
  subject: string,
  budget: Budget,
): Effect.Effect<void, RateLimitedError> =>
  Effect.gen(function* () {
    const timestamp = Date.now()
    const windowMillis = budget.windowSeconds * 1000
    const windowStart = Math.floor(timestamp / windowMillis) * windowMillis

    const rows = (yield* Effect.promise(
      () =>
        db.sql`
          INSERT INTO rate_limit (bucket, subject, window_start, count)
          VALUES (${bucket}, ${subject}, ${windowStart}, 1)
          ON CONFLICT (bucket, subject, window_start)
          DO UPDATE SET count = rate_limit.count + 1
          RETURNING count
        ` as Promise<ReadonlyArray<{ count: number }>>,
    ).pipe(Effect.orDie)) as ReadonlyArray<{ count: number }>

    const count = rows[0]?.count ?? 1
    if (count <= budget.limit) return
    return yield* Effect.fail(
      new RateLimitedError({
        message: `Too many attempts for ${bucket}`,
        bucket,
        retry_after_seconds: Math.max(1, Math.ceil((windowStart + windowMillis - timestamp) / 1000)),
      }),
    )
  })
