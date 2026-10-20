export * as HarnessExecution from "./execution.js"

import { Context, Deferred, Effect, FiberSet, Layer, Schema } from "effect"
import { Harness } from "@supercode/schema/harness"
import { SessionID } from "@supercode/schema/session-id"
import { KeyedMutex } from "../effect/keyed-mutex.js"
import { HarnessProcess } from "./process.js"
import { HarnessStore } from "./store.js"

export class ActiveRunConflict extends Schema.TaggedError<ActiveRunConflict>()("HarnessExecution.ActiveRunConflict", {
  sessionID: SessionID,
  activeRunID: Harness.RunID,
  requestedRunID: Harness.RunID,
}) {}

export class UnboundSession extends Schema.TaggedError<UnboundSession>()("HarnessExecution.UnboundSession", {
  sessionID: SessionID,
}) {}

export class ProviderMismatch extends Schema.TaggedError<ProviderMismatch>()("HarnessExecution.ProviderMismatch", {
  sessionID: SessionID,
  expected: Harness.Provider,
  actual: Harness.Provider,
}) {}

export interface LaunchInput {
  readonly sessionID: SessionID
  readonly launchID: Harness.LaunchID
  readonly runID: Harness.RunID
  readonly provider: Harness.Provider
  readonly text: string
  /** Immutable redacted evidence captured by admission before process spawn. */
  readonly evidence?: Harness.LaunchEvidence
}

export interface Events {
  readonly launchAdmitted: (input: {
    readonly sessionID: SessionID
    readonly launchID: Harness.LaunchID
    readonly provider: Harness.Provider
    readonly evidence?: Harness.LaunchEvidence
  }) => Effect.Effect<void>
  readonly runAdmitted: (input: {
    readonly sessionID: SessionID
    readonly launchID: Harness.LaunchID
    readonly runID: Harness.RunID
    readonly text: string
  }) => Effect.Effect<void>
  readonly runTerminalized: (input: {
    readonly sessionID: SessionID
    readonly runID: Harness.RunID
    readonly status: "succeeded" | "failed" | "interrupted"
  }) => Effect.Effect<void>
  readonly launchEnded: (input: {
    readonly sessionID: SessionID
    readonly launchID: Harness.LaunchID
    readonly reason: "exited" | "interrupted" | "failed"
    readonly exitCode: number | null
  }) => Effect.Effect<void>
  readonly recoveryRequired: (input: {
    readonly sessionID: SessionID
    readonly launchID: Harness.LaunchID
    readonly reason: string
  }) => Effect.Effect<void>
}

export interface Dependencies {
  readonly store: Pick<HarnessStore.Interface, "binding">
  readonly process: HarnessProcess.Interface
  readonly events: Events
}

export interface Interface {
  /** Snapshots live, process-local harness ownership. Recovery-held sessions are not live. */
  readonly active: Effect.Effect<ReadonlySet<SessionID>>
  readonly isActive: (sessionID: SessionID) => Effect.Effect<boolean>
  /** True when observation was lost and a later explicit recovery must inspect containment. */
  readonly isRecoveryRequired: (sessionID: SessionID) => Effect.Effect<boolean>
  /** Admits one server-owned provider launch for a bound harness session. */
  readonly launch: (
    input: LaunchInput,
  ) => Effect.Effect<void, ActiveRunConflict | UnboundSession | ProviderMismatch | HarnessProcess.Failure>
  /** Stops only a child process registered by this coordinator. */
  readonly interrupt: (sessionID: SessionID) => Effect.Effect<boolean, HarnessProcess.Failure>
  /** Waits for a live child to settle or for its observation to become uncertain. */
  readonly awaitIdle: (sessionID: SessionID) => Effect.Effect<void>
}

/** Process-local owner for server-started harness children. */
export class Service extends Context.Service<Service, Interface>()("@supercode/HarnessExecution") {}

interface State {
  readonly input: LaunchInput
  readonly process: HarnessProcess.Owned
  readonly done: Deferred.Deferred<void>
  stopping: boolean
  recoveryRequired: boolean
}

/**
 * Makes a coordinator with no replay path. A failed wait keeps the Session ID
 * reserved until a later recovery implementation has proved containment exited.
 */
export const make = (dependencies: Dependencies) =>
  Effect.gen(function* () {
    const fork = yield* FiberSet.makeRuntime<never, void, never>()
    const locks = KeyedMutex.makeUnsafe<SessionID>()
    const states = new Map<SessionID, State>()

    const settle = (state: State, exit: HarnessProcess.Exit) =>
      locks.withLock(state.input.sessionID)(
        Effect.gen(function* () {
          if (states.get(state.input.sessionID) !== state || state.recoveryRequired) return
          const status = state.stopping ? "interrupted" : exit.code === 0 ? "succeeded" : "failed"
          const reason = state.stopping ? "interrupted" : exit.code === 0 ? "exited" : "failed"
          yield* dependencies.events.runTerminalized({
            sessionID: state.input.sessionID,
            runID: state.input.runID,
            status,
          })
          yield* dependencies.events.launchEnded({
            sessionID: state.input.sessionID,
            launchID: state.input.launchID,
            reason,
            exitCode: exit.code,
          })
          states.delete(state.input.sessionID)
          yield* Deferred.succeed(state.done, undefined)
        }),
      )

    const requireRecovery = (state: State, reason: string) =>
      locks.withLock(state.input.sessionID)(
        Effect.gen(function* () {
          if (states.get(state.input.sessionID) !== state || state.recoveryRequired) return
          state.recoveryRequired = true
          yield* dependencies.events.recoveryRequired({
            sessionID: state.input.sessionID,
            launchID: state.input.launchID,
            reason,
          })
          yield* Deferred.succeed(state.done, undefined)
        }),
      )

    const observe = (state: State) =>
      state.process.wait.pipe(
        Effect.matchEffect({
          onSuccess: (exit) => settle(state, exit),
          onFailure: (error) => requireRecovery(state, error.message),
        }),
      )

    const launch = (input: LaunchInput) =>
      locks.withLock(input.sessionID)(
        Effect.gen(function* () {
          const current = states.get(input.sessionID)
          if (current) {
            return yield* Effect.fail(
              new ActiveRunConflict({
                sessionID: input.sessionID,
                activeRunID: current.input.runID,
                requestedRunID: input.runID,
              }),
            )
          }
          const binding = yield* dependencies.store.binding(input.sessionID)
          if (!binding) return yield* Effect.fail(new UnboundSession({ sessionID: input.sessionID }))
          if (binding.provider !== input.provider) {
            return yield* Effect.fail(
              new ProviderMismatch({
                sessionID: input.sessionID,
                expected: binding.provider,
                actual: input.provider,
              }),
            )
          }
          yield* dependencies.events.launchAdmitted({
            sessionID: input.sessionID,
            launchID: input.launchID,
            provider: input.provider,
            ...(input.evidence === undefined ? {} : { evidence: input.evidence }),
          })
          yield* dependencies.events.runAdmitted({
            sessionID: input.sessionID,
            launchID: input.launchID,
            runID: input.runID,
            text: input.text,
          })
          const process = yield* dependencies.process
            .spawn({
              sessionID: input.sessionID,
              launchID: input.launchID,
              provider: input.provider,
            })
            .pipe(
              Effect.tapError(() =>
                dependencies.events
                  .runTerminalized({
                    sessionID: input.sessionID,
                    runID: input.runID,
                    status: "failed",
                  })
                  .pipe(
                    Effect.andThen(
                      dependencies.events.launchEnded({
                        sessionID: input.sessionID,
                        launchID: input.launchID,
                        reason: "failed",
                        exitCode: null,
                      }),
                    ),
                  ),
              ),
            )
          const state: State = {
            input,
            process,
            done: yield* Deferred.make<void>(),
            stopping: false,
            recoveryRequired: false,
          }
          states.set(input.sessionID, state)
          fork(observe(state))
        }),
      )

    const interrupt = (sessionID: SessionID) =>
      locks.withLock(sessionID)(
        Effect.gen(function* () {
          const state = states.get(sessionID)
          if (!state || state.recoveryRequired) return false
          yield* state.process.stop.pipe(
            Effect.tap(() =>
              Effect.sync(() => {
                state.stopping = true
              }),
            ),
            Effect.tapError((error) => {
              state.recoveryRequired = true
              return dependencies.events
                .recoveryRequired({
                  sessionID: state.input.sessionID,
                  launchID: state.input.launchID,
                  reason: error.message,
                })
                .pipe(Effect.andThen(Deferred.succeed(state.done, undefined)))
            }),
          )
          return true
        }),
      )

    return {
      active: Effect.sync(
        () => new Set([...states].flatMap(([sessionID, state]) => (state.recoveryRequired ? [] : [sessionID]))),
      ),
      isActive: (sessionID) => Effect.sync(() => !states.get(sessionID)?.recoveryRequired && states.has(sessionID)),
      isRecoveryRequired: (sessionID) => Effect.sync(() => states.get(sessionID)?.recoveryRequired ?? false),
      launch,
      interrupt,
      awaitIdle: (sessionID) => {
        const state = states.get(sessionID)
        if (!state) return Effect.void
        return Deferred.await(state.done)
      },
    } satisfies Interface
  })

/** Allows a server composition root to supply the owned process adapter explicitly. */
export const layer = (dependencies: Dependencies) =>
  Layer.effect(Service, make(dependencies).pipe(Effect.map(Service.of)))
