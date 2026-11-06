export * as SessionRunnerRetry from "./retry.js"

import { AIError, isRetryable } from "@plasma/ai"
import { Agent } from "@plasma/schema/agent"
import { Model } from "@plasma/schema/model"
import { SessionError } from "@plasma/schema/session-error"
import { Clock, Deferred, Duration, Effect, Pull, Schedule } from "effect"
import { Bus } from "../../bus.js"
import type { PluginHooks } from "../../plugin/hooks.js"
import { SessionEvent } from "../event.js"
import { SessionMessage } from "../message.js"
import { SessionSchema } from "../schema.js"

export { isRetryable }

interface Input {
  readonly cause: AIError
  readonly error: SessionError.Error
  readonly agent: Agent.ID
  readonly model: Model.Ref
  readonly hook: (event: PluginHooks.Domains["session"]["retry"]) => Effect.Effect<void>
  readonly retry: boolean
}

export interface Decision {
  readonly retry: true
  readonly attempt: number
  readonly delay: number
  /** The provider named a Retry-After window, so consumers can publish when work resumes. */
  readonly providerWait?: boolean
}

/** Bound provider-requested delays so a hostile or buggy retry-after cannot stall a session for hours. */
const RETRY_AFTER_MAX = Duration.toMillis("15 minutes")

const retryAfter = (input: Input) => {
  if (input.cause.reason._tag === "RateLimit" || input.cause.reason._tag === "ProviderInternal")
    return input.cause.reason.retryAfterMs === undefined
      ? undefined
      : Math.min(input.cause.reason.retryAfterMs, RETRY_AFTER_MAX)
  return undefined
}

// Exponential from 2s capped at 10s per gap, for 10 retries: 2, 4, 8, then 10 × 7, about 84s of
// waiting when every attempt fails (67–101s with jitter). `min` takes the faster schedule, so the
// cap applies per gap; `max` with `recurs` bounds the count.
const schedule = Schedule.max([
  Schedule.min([Schedule.exponential("2 seconds"), Schedule.spaced("10 seconds")]),
  Schedule.recurs(10),
]).pipe(
  Schedule.jittered,
  Schedule.setInputType<Input>(),
  Schedule.modifyDelay(({ input, duration: delay }) => {
    const minimum = retryAfter(input)
    const duration = minimum === undefined ? delay : Duration.max(delay, Duration.millis(minimum))
    return Effect.succeed(Duration.millis(Math.ceil(Duration.toMillis(duration))))
  }),
)

export const policy = (sessionID: SessionSchema.ID) =>
  Effect.gen(function* () {
    const step = yield* Schedule.toStep(schedule)
    let attempt = 1
    return (input: Input) =>
      Effect.gen(function* () {
        const now = yield* Clock.currentTimeMillis
        const next = yield* step(now, input).pipe(Pull.catchDone(() => Effect.succeed(undefined)))
        if (!next) return { retry: false as const }
        const [, duration] = next
        attempt++
        const delay = Math.ceil(Duration.toMillis(duration))
        const event: PluginHooks.Domains["session"]["retry"] = {
          sessionID,
          agent: input.agent,
          model: input.model,
          error: input.error,
          attempt,
          decision: input.retry ? { retry: true, delay } : { retry: false },
        }
        yield* input.hook(event)
        if (!event.decision.retry) return event.decision
        const normalized =
          Number.isFinite(event.decision.delay) && event.decision.delay >= 0 ? Math.ceil(event.decision.delay) : delay
        return {
          retry: true as const,
          attempt,
          delay: normalized,
          ...(retryAfter(input) === undefined ? {} : { providerWait: true }),
        }
      })
  })

// Steps waiting out a retry backoff, by Session. Like execution itself this is process-local, so a skip
// reaches only a Step running in this process. The runner creates a retry per Step, hence module scope.
const waiting = new Map<string, Deferred.Deferred<void>>()

/** Ends a Session's pending retry backoff now. False when no Step of that Session is waiting. */
export const skip = (sessionID: SessionSchema.ID) =>
  Effect.suspend(() => {
    const pending = waiting.get(sessionID)
    return pending ? Deferred.succeed(pending, undefined) : Effect.succeed(false)
  })

export const make = (bus: Bus.Interface, sessionID: SessionSchema.ID) =>
  Effect.gen(function* () {
    const decide = yield* policy(sessionID)
    const wait = (input: {
      readonly decision: Decision
      readonly assistantMessageID: SessionMessage.ID
      readonly error: SessionError.Error
    }) =>
      Effect.acquireUseRelease(
        // Registered before the schedule is published, so a skip sent on seeing it always lands.
        Deferred.make<void>().pipe(Effect.tap((skipped) => Effect.sync(() => waiting.set(sessionID, skipped)))),
        (skipped) =>
          Effect.gen(function* () {
            const scheduled = yield* Clock.currentTimeMillis
            yield* bus.publish(SessionEvent.RetryScheduled, {
              sessionID,
              assistantMessageID: input.assistantMessageID,
              attempt: input.decision.attempt,
              at: scheduled + input.decision.delay,
              error: input.error,
              // Only a provider Retry-After is a wait; ordinary backoff is retry scheduling.
              ...(input.decision.providerWait ? { waitingUntil: scheduled + input.decision.delay } : {}),
            })
            const remaining = Math.max(0, scheduled + input.decision.delay - (yield* Clock.currentTimeMillis))
            yield* Effect.raceFirst(Effect.sleep(Duration.millis(remaining)), Deferred.await(skipped))
          }),
        (skipped) =>
          Effect.sync(() => {
            if (waiting.get(sessionID) === skipped) waiting.delete(sessionID)
          }),
      )
    return { decide, wait }
  })
