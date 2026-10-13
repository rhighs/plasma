import { LayerNode } from "@supercode/util/effect/layer-node"
import { Global } from "@supercode/util/global"
import { run } from "@supercode/tui"
import { Commands } from "../commands"
import { Runtime } from "../../framework/runtime"
import { Config } from "../../config"
import { Context, Effect, FileSystem, Option, Queue } from "effect"
import { ServerConnection } from "../../services/server-connection"
import { Npm } from "@supercode/util/npm"
import { SUPERCODE_ARTIFACT, SUPERCODE_CHANNEL, SUPERCODE_VERSION } from "../../version"
import { Env } from "../../env"
import { createSelfReload, requestInstalledRelaunch } from "../../self-reload"
import type { TuiReloadState } from "@supercode/tui"
import { SessionMessage } from "@supercode/schema/session-message"

export default Runtime.handler(Commands, (input) =>
  Effect.gen(function* () {
    const handoff = yield* Effect.scoped(
      Effect.gen(function* () {
        const reload = yield* Effect.tryPromise(() => createSelfReload()).pipe(
          Effect.tapError((error) => Effect.logWarning("live reload unavailable", { error })),
          Effect.catch(() => Effect.succeed(undefined)),
        )
        if (reload) yield* Effect.addFinalizer(() => Effect.sync(reload.close))
        let state: TuiReloadState | undefined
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
                ? "› supercode · restarting background server (version mismatch)\n"
                : "› supercode · starting background server\n",
            )
          },
        })
        const config = yield* Config.Service
        const npm = yield* Npm.Service
        const fileSystem = yield* FileSystem.FileSystem
        const runServicePromise = Effect.runPromiseWith(Context.make(FileSystem.FileSystem, fileSystem))
        const context = yield* Effect.context<FileSystem.FileSystem>()
        const runFork = Effect.runForkWith(context)
        const runPromise = Effect.runPromiseWith(context)
        const service = server.service
        yield* run({
          app: {
            name: process.env.SUPERCODE_CLIENT ?? SUPERCODE_ARTIFACT,
            version: SUPERCODE_VERSION,
            channel: process.env.SUPERCODE_TUI_CHANNEL ?? SUPERCODE_CHANNEL,
          },
          server: {
            endpoint: server.endpoint,
            service: service
              ? {
                  reconnect: (signal) => runServicePromise(service.reconnect(), { signal }),
                  restart: () => runServicePromise(service.restart()),
                }
              : undefined,
          },
          args: {
            continue: startup.routeConsumed ? false : input.continue,
            sessionID: startup.routeConsumed ? undefined : requestedSession,
            prompt: startup.promptConsumed ? undefined : requestedPrompt,
            auto: input.auto || input.yolo || input.dangerouslySkipPermissions,
          },
          reload: reload
            ? {
                signal: reload.signal,
                initialState: previous,
                startup,
                reportState: (next) => {
                  state = next
                },
              }
            : undefined,
          config: {
            path: config.path,
            get: () => runPromise(config.get()),
            update: (update) => runPromise(config.update(update)),
          },
          packages: {
            prepare: (spec, install = true) => runPromise(install ? npm.add(spec) : npm.resolve(spec)),
          },
          environment: requestedServer === undefined ? Env.session() : undefined,
          log: (level, message, tags) => {
            const effect =
              level === "debug"
                ? Effect.logDebug(message, tags)
                : level === "warn"
                  ? Effect.logWarning(message, tags)
                  : level === "error"
                    ? Effect.logError(message, tags)
                    : Effect.logInfo(message, tags)
            runFork(effect)
          },
        }).pipe(Effect.provide(LayerNode.compile(Global.node)))
        if (!reload?.signal.aborted) return
        return { executable: yield* Effect.promise(() => reload.replacement), state }
      }),
    )
    if (!handoff) return
    process.exitCode = yield* Effect.tryPromise(() => requestInstalledRelaunch(handoff.executable, handoff.state))
  }),
)
