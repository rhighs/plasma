import { Commands } from "../commands"
import { Runtime } from "../../framework/runtime"
import { Effect, Option, Queue } from "effect"
import { ServerConnection } from "../../services/server-connection"
import { ServiceConfig } from "../../services/service-config"
import { Env } from "../../env"
import { createSelfReload, requestInstalledRelaunch, type InstalledExecutable } from "../../self-reload"
import type { TuiReloadState } from "../../reload-state"
import { SessionMessage } from "@plasma/schema/session-message"
import {
  handshake,
  reloadStateFile,
  runTuiProcess,
  TUI_RELOAD_EXIT_CODE,
  TuiBinaryMissingError,
  TuiVersionMismatchError,
} from "../../tui-process"

export default Runtime.handler(Commands, (input) =>
  Effect.gen(function* () {
    // The interactive client asks for every permission in its request zone; there is no auto-accept to turn on.
    if (input.auto || input.yolo || input.dangerouslySkipPermissions) {
      process.stderr.write(AUTO_REFUSED + "\n")
      process.exitCode = 2
      return
    }
    if (input.inline && input.fullscreen) {
      process.stderr.write(SCREEN_CONFLICT + "\n")
      process.exitCode = 2
      return
    }
    const handoff = yield* Effect.scoped(
      Effect.gen(function* () {
        const reload = yield* Effect.tryPromise(() => createSelfReload()).pipe(
          Effect.tapError((error) => Effect.logWarning("live reload unavailable", { error })),
          Effect.catch(() => Effect.succeed(undefined)),
        )
        if (reload) yield* Effect.addFinalizer(() => Effect.sync(reload.close))
        const requestedDirectory = Option.getOrUndefined(input.directory)
        const requestedServer = Option.getOrUndefined(input.server)
        const requestedSession = Option.getOrUndefined(input.session)
        const requestedPrompt = Option.getOrUndefined(input.prompt)
        const previous = reload?.executable.handoff?.state
        const startup = {
          routeConsumed: previous?.startup.routeConsumed ?? (!input.continue && requestedSession === undefined),
          promptConsumed: previous?.startup.promptConsumed ?? requestedPrompt === undefined,
          promptID:
            previous?.startup.promptID ?? (requestedPrompt === undefined ? undefined : SessionMessage.ID.create()),
        }
        if (requestedDirectory !== undefined) process.chdir(requestedDirectory)
        const serviceStarts = yield* Queue.unbounded<{
          readonly reason: "missing" | "version-mismatch"
          readonly previousVersion?: string
        }>()
        yield* Queue.take(serviceStarts).pipe(
          Effect.flatMap((event) => Effect.logInfo("background service starting", event)),
          Effect.forever,
          Effect.forkScoped,
        )
        const server = yield* ServerConnection.resolve({
          server: requestedServer,
          standalone: input.standalone,
          mismatch: "replace",
          onStart: (reason, previousVersion) => {
            Queue.offerUnsafe(serviceStarts, { reason, previousVersion })
            process.stderr.write(
              reason === "version-mismatch"
                ? "› plasma · restarting background server (version mismatch)\n"
                : "› plasma · starting background server\n",
            )
          },
        })
        const registrationFile =
          requestedServer === undefined && !input.standalone ? (yield* ServiceConfig.options()).file : undefined
        const stateFile = reload ? reloadStateFile() : undefined
        const result = yield* Effect.tryPromise({
          try: () =>
            runTuiProcess({
              handshake: handshake(server.endpoint, {
                registrationFile,
                args: {
                  continue: startup.routeConsumed ? false : input.continue,
                  sessionID: startup.routeConsumed ? undefined : requestedSession,
                  prompt: startup.promptConsumed ? undefined : requestedPrompt,
                  ...(input.inline ? { screen: "inline" as const } : {}),
                  ...(input.fullscreen ? { screen: "fullscreen" as const } : {}),
                },
                initialState: previous,
              }),
              reloadStateFile: stateFile,
              environment: Env.session(),
              signal: reload?.signal,
            }),
          catch: (error) => error,
        }).pipe(
          Effect.catchIf(
            (error) => error instanceof TuiBinaryMissingError || error instanceof TuiVersionMismatchError,
            (error) =>
              Effect.sync(() => {
                process.stderr.write(error.message + "\n")
                process.exitCode = 1
                return undefined
              }),
          ),
        )
        if (!result) return
        if (!reload) {
          if (result.exitCode !== 0) process.exitCode = result.exitCode
          return
        }
        const replaced = reload.signal.aborted
        if (result.exitCode !== TUI_RELOAD_EXIT_CODE && !replaced) {
          if (result.exitCode !== 0) process.exitCode = result.exitCode
          return
        }
        const executable = replaced ? yield* Effect.promise(() => reload.replacement) : reload.executable
        return { executable, state: result.reloadState } satisfies {
          executable: InstalledExecutable
          state: TuiReloadState | undefined
        }
      }),
    )
    if (!handoff) return
    process.exitCode = yield* Effect.tryPromise(() => requestInstalledRelaunch(handoff.executable, handoff.state))
  }),
)

const AUTO_REFUSED =
  "plasma: --auto, --yolo and --dangerously-skip-permissions do not apply to the interactive TUI, which asks for each permission. Use them with `plasma run`."

const SCREEN_CONFLICT = "plasma: --inline and --fullscreen choose opposite screens; pass one of them."
