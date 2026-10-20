import { describe, expect } from "bun:test"
import { Deferred, Effect, Layer } from "effect"
import { HarnessExecution } from "@supercode/core/harness/execution"
import { HarnessProcess } from "@supercode/core/harness/process"
import { Harness } from "@supercode/schema/harness"
import { SessionID } from "@supercode/schema/session-id"
import { testEffect } from "./lib/effect"

const it = testEffect(Layer.empty)

const first = {
  sessionID: SessionID.make("ses_harness_execution_first"),
  launchID: Harness.LaunchID.make("hlaunch_execution_first"),
  runID: Harness.RunID.make("hrun_execution_first"),
  provider: "codex" as const,
  text: "Build the server-owned harness coordinator",
}

const second = {
  sessionID: SessionID.make("ses_harness_execution_second"),
  launchID: Harness.LaunchID.make("hlaunch_execution_second"),
  runID: Harness.RunID.make("hrun_execution_second"),
  provider: "codex" as const,
  text: "Run independently",
}

const fixture = (
  binding: (
    sessionID: SessionID,
  ) => Effect.Effect<{ readonly sessionID: SessionID; readonly provider: Harness.Provider } | undefined> = (
    sessionID,
  ) => Effect.succeed({ sessionID, provider: "codex" }),
  input?: { readonly onRunTerminalized?: () => Effect.Effect<void> },
) =>
  Effect.gen(function* () {
    const exits = new Map<Harness.LaunchID, Deferred.Deferred<HarnessProcess.Exit, HarnessProcess.Failure>>()
    const events: Array<{ readonly type: string; readonly input: unknown }> = []
    const starts: HarnessProcess.Input[] = []
    const stops: Harness.LaunchID[] = []
    const record = (type: string) => (input: unknown) =>
      Effect.sync(() => {
        events.push({ type, input })
      })
    const process: HarnessProcess.Interface = {
      spawn: (input) =>
        Effect.gen(function* () {
          starts.push(input)
          const exit = yield* Deferred.make<HarnessProcess.Exit, HarnessProcess.Failure>()
          exits.set(input.launchID, exit)
          return {
            wait: Deferred.await(exit),
            stop: Effect.sync(() => {
              stops.push(input.launchID)
            }),
          }
        }),
    }
    const execution = yield* HarnessExecution.make({
      store: { binding },
      process,
      events: {
        launchAdmitted: record("launch.admitted"),
        runAdmitted: record("run.admitted"),
        runTerminalized: (value) =>
          record("run.terminalized")(value).pipe(Effect.andThen(input?.onRunTerminalized?.() ?? Effect.void)),
        launchEnded: record("launch.ended"),
        recoveryRequired: record("launch.recovery-required"),
      },
    })
    const exit = (launchID: Harness.LaunchID, code: number | null) => {
      const deferred = exits.get(launchID)
      if (!deferred) return Effect.die(new Error(`Launch was never spawned: ${launchID}`))
      return Deferred.succeed(deferred, { code })
    }
    const fail = (launchID: Harness.LaunchID, error: HarnessProcess.Failure) => {
      const deferred = exits.get(launchID)
      if (!deferred) return Effect.die(new Error(`Launch was never spawned: ${launchID}`))
      return Deferred.fail(deferred, error)
    }
    return { execution, events, starts, stops, exit, fail }
  })

describe("HarnessExecution", () => {
  it.effect("owns exactly one active provider run for a session", () =>
    Effect.gen(function* () {
      const harness = yield* fixture()

      yield* harness.execution.launch(first)
      const conflict = yield* harness.execution
        .launch({
          ...first,
          launchID: Harness.LaunchID.make("hlaunch_execution_conflict"),
          runID: Harness.RunID.make("hrun_execution_conflict"),
        })
        .pipe(Effect.flip)

      expect(conflict).toMatchObject({
        _tag: "HarnessExecution.ActiveRunConflict",
        sessionID: first.sessionID,
        activeRunID: first.runID,
      })
      expect(harness.starts).toEqual([
        { sessionID: first.sessionID, launchID: first.launchID, provider: first.provider },
      ])
      expect(yield* harness.execution.isActive(first.sessionID)).toBeTrue()

      yield* harness.exit(first.launchID, 0)
      yield* harness.execution.awaitIdle(first.sessionID)

      expect(harness.events.map((event) => event.type)).toEqual([
        "launch.admitted",
        "run.admitted",
        "run.terminalized",
        "launch.ended",
      ])
      expect(yield* harness.execution.isActive(first.sessionID)).toBeFalse()
    }),
  )

  it.effect("allows different harness sessions to own independent server launches", () =>
    Effect.gen(function* () {
      const harness = yield* fixture()

      yield* Effect.all([harness.execution.launch(first), harness.execution.launch(second)], {
        concurrency: "unbounded",
      })

      expect(yield* harness.execution.active).toEqual(new Set([first.sessionID, second.sessionID]))
      yield* harness.exit(first.launchID, 0)
      yield* harness.exit(second.launchID, 0)
      yield* Effect.all([harness.execution.awaitIdle(first.sessionID), harness.execution.awaitIdle(second.sessionID)])
    }),
  )

  it.effect("requires an existing matching harness binding before process spawn", () =>
    Effect.gen(function* () {
      const missing = yield* fixture(() => Effect.succeed(undefined))
      const missingError = yield* missing.execution.launch(first).pipe(Effect.flip)

      expect(missingError).toMatchObject({
        _tag: "HarnessExecution.UnboundSession",
        sessionID: first.sessionID,
      })
      expect(missing.starts).toEqual([])
      expect(missing.events).toEqual([])

      const mismatched = yield* fixture((sessionID) => Effect.succeed({ sessionID, provider: "claude" }))
      const mismatchError = yield* mismatched.execution.launch(first).pipe(Effect.flip)

      expect(mismatchError).toMatchObject({
        _tag: "HarnessExecution.ProviderMismatch",
        sessionID: first.sessionID,
        expected: "claude",
        actual: "codex",
      })
      expect(mismatched.starts).toEqual([])
    }),
  )

  it.effect("marks uncertain process observation for recovery without replaying the run", () =>
    Effect.gen(function* () {
      const harness = yield* fixture()

      yield* harness.execution.launch(first)
      yield* harness.fail(
        first.launchID,
        new HarnessProcess.Failure({ operation: "wait", message: "lost owned-process observation" }),
      )
      yield* harness.execution.awaitIdle(first.sessionID)

      expect(yield* harness.execution.isRecoveryRequired(first.sessionID)).toBeTrue()
      expect(yield* harness.execution.isActive(first.sessionID)).toBeFalse()
      expect(
        yield* harness.execution
          .launch({
            ...first,
            launchID: Harness.LaunchID.make("hlaunch_execution_replay"),
            runID: Harness.RunID.make("hrun_execution_replay"),
          })
          .pipe(Effect.flip),
      ).toMatchObject({ _tag: "HarnessExecution.ActiveRunConflict", sessionID: first.sessionID })
      expect(harness.starts).toHaveLength(1)
      expect(harness.events.map((event) => event.type)).toContain("launch.recovery-required")
      expect(harness.execution).not.toHaveProperty("recover")
    }),
  )

  it.effect("interrupts only the registered server-owned launch", () =>
    Effect.gen(function* () {
      const harness = yield* fixture()

      yield* harness.execution.launch(first)
      expect(yield* harness.execution.interrupt(second.sessionID)).toBeFalse()
      expect(yield* harness.execution.interrupt(first.sessionID)).toBeTrue()
      expect(harness.stops).toEqual([first.launchID])

      yield* harness.exit(first.launchID, null)
      yield* harness.execution.awaitIdle(first.sessionID)
      expect(harness.events.find((event) => event.type === "run.terminalized")?.input).toMatchObject({
        status: "interrupted",
      })
    }),
  )

  it.effect("publishes terminal callbacks after releasing its execution lock", () =>
    Effect.gen(function* () {
      let execution: HarnessExecution.Interface | undefined
      const harness = yield* fixture(undefined, {
        onRunTerminalized: () => {
          if (!execution) return Effect.die(new Error("Execution was not initialized."))
          return execution.interrupt(first.sessionID).pipe(
            Effect.asVoid,
            Effect.catch(() => Effect.void),
          )
        },
      })
      execution = harness.execution

      yield* harness.execution.launch(first)
      yield* harness.exit(first.launchID, 0)
      yield* harness.execution.awaitIdle(first.sessionID)

      expect(harness.events.map((event) => event.type)).toEqual([
        "launch.admitted",
        "run.admitted",
        "run.terminalized",
        "launch.ended",
      ])
      expect(yield* harness.execution.isActive(first.sessionID)).toBeFalse()
    }),
  )
})
