export * as HarnessProcess from "./process.js"

import { Context, Effect, Schema } from "effect"
import { Harness } from "@plasma/schema/harness"
import { SessionID } from "@plasma/schema/session-id"

export const Exit = Schema.Struct({ code: Schema.NullOr(Schema.Int) }).annotate({
  identifier: "HarnessProcess.Exit",
})
export type Exit = typeof Exit.Type

export class Failure extends Schema.TaggedError<Failure>()("HarnessProcess.Failure", {
  operation: Schema.Literals(["spawn", "stop", "wait"]),
  message: Schema.String,
}) {}

export interface Input {
  readonly sessionID: SessionID
  readonly launchID: Harness.LaunchID
  readonly provider: Harness.Provider
}

export interface Owned {
  readonly wait: Effect.Effect<Exit, Failure>
  readonly stop: Effect.Effect<void, Failure>
}

/**
 * Creates contained provider processes. Implementations must expose only children
 * that Plasma itself started, never arbitrary PIDs or inherited processes.
 */
export interface Interface {
  readonly spawn: (input: Input) => Effect.Effect<Owned, Failure>
}

export class Service extends Context.Service<Service, Interface>()("@plasma/HarnessProcess") {}
