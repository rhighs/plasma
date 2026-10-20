export * as HarnessProcess from "./process.js"

import { Context, Effect, Schema } from "effect"
import { Harness } from "@supercode/schema/harness"
import { SessionID } from "@supercode/schema/session-id"

export const Exit = Schema.Struct({ code: Schema.NullOr(Schema.Int) }).annotate({
  identifier: "HarnessProcess.Exit",
})
export type Exit = typeof Exit.Type

export class Failure extends Schema.TaggedError<Failure>()("HarnessProcess.Failure", {
  operation: Schema.Literals(["spawn", "stop", "wait"]),
  message: Schema.String,
}) {}

/** Input accepted by the server-owned child process factory. */
export interface Input {
  readonly sessionID: SessionID
  readonly launchID: Harness.LaunchID
  readonly provider: Harness.Provider
}

/** A process that was created and remains owned by this server process. */
export interface Owned {
  readonly wait: Effect.Effect<Exit, Failure>
  readonly stop: Effect.Effect<void, Failure>
}

/**
 * Creates contained provider processes. Implementations must expose only children
 * that Supercode itself started, never arbitrary PIDs or inherited processes.
 */
export interface Interface {
  readonly spawn: (input: Input) => Effect.Effect<Owned, Failure>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/HarnessProcess") {}
