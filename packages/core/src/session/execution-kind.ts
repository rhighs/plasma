export * as SessionExecutionKind from "./execution-kind.js"

import { Session } from "@supercode/schema/session"
import { Effect, Schema } from "effect"

/** A server-owned harness must never enter the native runner's Core paths. */
export class NativeExecutionRequiredError extends Schema.TaggedError<NativeExecutionRequiredError>()(
  "Session.NativeExecutionRequiredError",
  { sessionID: Session.ID },
) {}

/** Harness removal is a distinct server-owned lifecycle operation. */
export class HarnessExecutionRequiredError extends Schema.TaggedError<HarnessExecutionRequiredError>()(
  "Session.HarnessExecutionRequiredError",
  { sessionID: Session.ID },
) {}

/** Historical sessions without a persisted kind retain native execution semantics. */
export const requireNative = (session: Session.Info) => {
  if (session.executionKind !== "harness" && session.harness === undefined) return Effect.void
  return Effect.fail(new NativeExecutionRequiredError({ sessionID: session.id }))
}

export const requireHarness = (session: Session.Info) => {
  if (session.executionKind === "harness" || session.harness !== undefined) return Effect.void
  return Effect.fail(new HarnessExecutionRequiredError({ sessionID: session.id }))
}
