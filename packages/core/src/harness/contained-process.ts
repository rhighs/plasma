export * as HarnessContainedProcess from "./contained-process.js"

import { Cause, Duration, Effect, Exit, Fiber, Queue, Scope, Stream } from "effect"
import { ChildProcess } from "effect/unstable/process"
import { Environment } from "../environment/index.js"
import { HarnessEnvironment } from "./environment.js"
import { HarnessGuardian } from "./guardian.js"
import { HarnessProcess } from "./process.js"

const FORCE_KILL_AFTER = Duration.seconds(1)

/** A launch command built by server-side provider admission, never by a client request. */
export interface Command {
  readonly executable: string
  readonly args: ReadonlyArray<string>
  readonly cwd: string
  /** Explicit provider launch values, merged into the minimal inherited environment. */
  readonly environment?: Readonly<Record<string, string>>
}

/** Core-internal stdin capability for one owned child. It deliberately exposes no child handle. */
export interface Control {
  readonly write: (bytes: Uint8Array) => Effect.Effect<void, Error>
}

/** A byte chunk from one provider pipe, delivered only to Core's internal bridge. */
export interface Output {
  readonly stream: "stdout" | "stderr"
  readonly bytes: Uint8Array
}

/**
 * Core-only process/adapter seam. Registration happens before output delivery; each stream preserves
 * its own byte ordering and is decoupled from callback work so parser or projection latency cannot
 * block the child pipe.
 */
export interface Bridge {
  readonly started?: (input: HarnessProcess.Input, control: Control) => Effect.Effect<void>
  readonly output?: (input: HarnessProcess.Input, output: Output) => Effect.Effect<void>
}

export interface Options {
  /** The server owns this factory; `spawn` itself accepts no executable, arguments, or environment. */
  readonly command: (input: HarnessProcess.Input) => Command
  /** Never cross this Core-only bridge into a Protocol, Server, or client surface. */
  readonly bridge?: Bridge
  /** Kept injectable so containment behavior can be verified without a one-second test delay. */
  readonly forceKillAfter?: Duration.Input
}

/**
 * Builds a process adapter whose only public child capability is waiting for or stopping a child
 * this server started. The optional bridge receives framed bytes and a queued stdin writer, but no
 * raw streams, PID, environment, or child handle escapes through `HarnessProcess.Owned`.
 */
export const make = (options: Options) =>
  Effect.gen(function* () {
    const environment = yield* Environment.Service
    const lifetime = yield* Effect.scope

    const spawn = Effect.fnUntraced(function* (input: HarnessProcess.Input) {
      const command = options.command(input)
      const scope = yield* Scope.fork(lifetime, "parallel")
      const forceKillAfter = Math.max(0, Duration.toMillis(options.forceKillAfter ?? FORCE_KILL_AFTER))
      const outerForceKillAfter = Number.isFinite(forceKillAfter)
        ? Duration.millis(forceKillAfter + 1_000)
        : Duration.infinity
      const liveness = yield* Queue.unbounded<Uint8Array, Cause.Done>()
      const handle = yield* environment.spawner
        .spawn(
          ChildProcess.make(process.execPath, HarnessGuardian.args, {
            cwd: command.cwd,
            env: HarnessEnvironment.child({ BUN_BE_BUN: "1" }),
            extendEnv: false,
            stdin: { stream: "pipe", endOnDone: false },
            stdout: "pipe",
            stderr: "pipe",
            additionalFds: {
              // fd 3 is never exposed to the provider. Its EOF proves only that this server process
              // has disappeared, so the guardian can terminate its own tree without durable PIDs.
              fd3: { type: "input", stream: Stream.fromQueue(liveness) },
              // Command details may include a profile directory or configured environment. Keep them
              // off argv and the guardian environment, then close the one-shot pipe before provider spawn.
              fd4: {
                type: "input",
                stream: Stream.fromIterable([
                  new TextEncoder().encode(
                    JSON.stringify({
                      executable: command.executable,
                      args: command.args,
                      cwd: command.cwd,
                      environment: HarnessEnvironment.child(command.environment),
                      forceKillAfter,
                    } satisfies HarnessGuardian.Config),
                  ),
                ]),
              },
              // fd 5 contains only this static first-party helper. The short argv bootstrap reads
              // and closes it before the helper reads fd 4 or launches the provider.
              fd5: {
                type: "input",
                stream: Stream.fromIterable([new TextEncoder().encode(HarnessGuardian.source)]),
              },
            },
            // The guardian owns a fresh POSIX group and supervises the provider's separate group.
            // On Windows the guardian joins a private kill-on-close Job Object before it starts the provider.
            detached: process.platform !== "win32",
            // Give the guardian its own graceful/fallback window before the outer process adapter
            // escalates. The outer group/tree kill still reaches only this guardian and its provider.
            forceKillAfter: outerForceKillAfter,
          }),
        )
        .pipe(
          Scope.provide(scope),
          Effect.catch(() =>
            Scope.close(scope, Exit.void).pipe(
              Effect.andThen(
                Effect.fail(
                  new HarnessProcess.Failure({
                    operation: "spawn",
                    message: "Failed to start the server-owned harness process.",
                  }),
                ),
              ),
            ),
          ),
        )
      let stopping = false
      const stop = Effect.gen(function* () {
        stopping = true
        yield* Queue.end(liveness).pipe(Effect.asVoid)
        const running = yield* handle.isRunning.pipe(
          Effect.mapError(
            () =>
              new HarnessProcess.Failure({
                operation: "stop",
                message: "Failed to inspect the server-owned harness process.",
              }),
          ),
        )
        if (!running) return
        const settled = yield* handle.exitCode.pipe(
          Effect.asVoid,
          Effect.catch(() => Effect.void),
          Effect.timeoutOption(outerForceKillAfter),
        )
        if (settled._tag === "Some") return
        yield* handle.kill({ killSignal: "SIGKILL", forceKillAfter: Duration.seconds(1) }).pipe(
          Effect.mapError(
            () =>
              new HarnessProcess.Failure({
                operation: "stop",
                message: "Failed to stop the server-owned harness process.",
              }),
          ),
        )
      })
      yield* Scope.addFinalizer(scope, stop.pipe(Effect.catch(() => Effect.void)))
      let inputClosed = false
      const outgoing = yield* Queue.unbounded<Uint8Array>()
      yield* Scope.addFinalizer(scope, Queue.shutdown(outgoing))
      yield* Stream.fromQueue(outgoing).pipe(
        Stream.run(handle.stdin),
        Effect.ensuring(
          Effect.sync(() => {
            inputClosed = true
          }),
        ),
        Effect.ignore,
        Effect.forkIn(scope, { startImmediately: true }),
      )
      const control: Control = {
        write: (bytes) =>
          inputClosed
            ? Effect.fail(new Error("The server-owned harness process is no longer available."))
            : Queue.offer(outgoing, bytes.slice()).pipe(
                Effect.flatMap((offered) =>
                  offered
                    ? Effect.void
                    : Effect.fail(new Error("The server-owned harness process is no longer available.")),
                ),
              ),
      }

      yield* (options.bridge?.started?.(input, control) ?? Effect.void).pipe(
        Effect.catchCause((cause) =>
          Scope.close(scope, Exit.failCause(cause)).pipe(
            Effect.andThen(
              Effect.fail(
                new HarnessProcess.Failure({
                  operation: "spawn",
                  message: "Failed to initialize the server-owned harness process.",
                }),
              ),
            ),
          ),
        ),
      )

      const drain = (stream: Output["stream"], source: typeof handle.stdout) =>
        Effect.gen(function* () {
          const output = yield* Queue.unbounded<Uint8Array, Cause.Done>()
          yield* Scope.addFinalizer(scope, Queue.shutdown(output))
          return yield* Effect.all(
            [
              source.pipe(
                Stream.runForEach((bytes) => Queue.offer(output, bytes).pipe(Effect.asVoid)),
                Effect.ensuring(Queue.end(output)),
              ),
              Stream.fromQueue(output).pipe(
                Stream.runForEach((bytes) =>
                  options.bridge?.output
                    ? options.bridge.output(input, { stream, bytes }).pipe(Effect.catchCause(() => Effect.void))
                    : Effect.void,
                ),
              ),
            ],
            { concurrency: "unbounded" },
          ).pipe(Effect.forkIn(scope, { startImmediately: true }))
        })
      const stdout = yield* drain("stdout", handle.stdout)
      const stderr = yield* drain("stderr", handle.stderr)

      const wait = Effect.gen(function* () {
        const exit = yield* handle.exitCode.pipe(
          Effect.map((code) => ({ code: stopping && Number(code) !== 0 ? null : Number(code) })),
          Effect.catch(() =>
            stopping
              ? Effect.succeed({ code: null })
              : Effect.fail(
                  new HarnessProcess.Failure({
                    operation: "wait",
                    message: "Lost observation of the server-owned harness process.",
                  }),
                ),
          ),
        )
        yield* Effect.all([Fiber.join(stdout), Fiber.join(stderr)], { concurrency: "unbounded" }).pipe(
          Effect.mapError(
            () =>
              new HarnessProcess.Failure({
                operation: "wait",
                message: "Lost output observation for the server-owned harness process.",
              }),
          ),
        )
        return exit
      }).pipe(Effect.onExit((exit) => Scope.close(scope, exit)))

      return { wait, stop } satisfies HarnessProcess.Owned
    })

    return { spawn } satisfies HarnessProcess.Interface
  })
