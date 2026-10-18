export * as ServerProcess from "./server-process"

import { NodeServices } from "@effect/platform-node"
import { Service, type DiscoverOptions } from "@supercode/client/effect/service"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Global } from "@supercode/util/global"
import { SUPERCODE_ARTIFACT, SUPERCODE_CHANNEL, SUPERCODE_VERSION } from "./version"
import { AppProcess } from "@supercode/util/process"
import { randomBytes, randomUUID } from "node:crypto"
import { Effect, Option, Redacted, Schedule, Schema } from "effect"
import { PersistentPty } from "@supercode/schema/persistent-pty"
import { HttpServer } from "effect/unstable/http"
import { Env } from "./env"
import { ServiceConfig } from "./services/service-config"
import { ServiceRegistration } from "./services/service-registration"
import { databasePath } from "./database-path"
import { Flock } from "@supercode/util/flock"
import path from "node:path"

export type Mode = "default" | "service" | "stdio"

export type Options = {
  readonly mode: Mode
  readonly hostname?: string
  readonly port?: number
  readonly cors?: readonly string[]
}

// The process effect lives until server shutdown; tracing it would parent every request to one process-lifetime trace.
export const run = Effect.fnUntraced(function* (options: Options) {
  return yield* processEffect(options).pipe(
    Effect.provide(
      LayerNode.compile(LayerNode.group([Global.node, AppProcess.node]), {
        replacements: [
          Global.node.replace(
            Global.layerWith(process.env.SUPERCODE_CONFIG_DIR ? { config: process.env.SUPERCODE_CONFIG_DIR } : {}),
          ),
        ],
      }),
    ),
    Effect.provide(NodeServices.layer),
  )
})

const processEffect = Effect.fnUntraced(function* (options: Options) {
  const inherited = process.env.SUPERCODE_PTY_HANDOFF
  delete process.env.SUPERCODE_PTY_HANDOFF
  const handoff =
    inherited === undefined
      ? undefined
      : yield* Schema.decodeUnknownEffect(Schema.fromJsonString(PersistentPty.Handoff))(inherited).pipe(
          Effect.mapError(() => new Error("Invalid PTY restart handoff")),
        )
  const global = yield* Global.Service
  if (options.mode === "service") yield* Effect.sync(() => process.chdir(global.home))
  return yield* Effect.scoped(
    Effect.gen(function* () {
      const foreground = options.mode === "default"
      const serviceOptions = options.mode === "service" ? yield* ServiceConfig.options() : undefined
      const config = options.mode === "service" ? yield* ServiceConfig.read() : {}
      const hostname = options.hostname ?? config.hostname ?? "127.0.0.1"
      const port = options.port ?? config.port ?? (options.mode === "service" ? ServiceConfig.defaultPort() : undefined)
      const incumbent =
        serviceOptions !== undefined && port !== undefined
          ? yield* Service.incumbent({ ...serviceOptions, url: serviceURL(hostname, port) })
          : undefined
      if (incumbent !== undefined) return
      const database = databasePath(global.data)
      const lock = lockDatabase(database, global.state).pipe(Effect.as(true))
      const owned =
        database === ":memory:" ||
        (yield* serviceOptions === undefined || port === undefined
          ? lock
          : Effect.raceFirst(
              lock,
              Service.incumbent({ ...serviceOptions, url: serviceURL(hostname, port) }).pipe(
                Effect.filterOrFail((value) => value !== undefined),
                Effect.retry(Schedule.spaced("100 millis")),
                Effect.as(false),
              ),
            ))
      if (!owned) return
      const { start } = yield* Effect.promise(() => import("@supercode/server/process"))
      const environmentPassword = yield* Env.password
      // Keep the lease credential out of the environment inherited by tools.
      if (options.mode === "stdio") {
        delete process.env.SUPERCODE_PASSWORD
      }
      const password =
        options.mode === "service"
          ? config.password || randomBytes(32).toString("base64url")
          : environmentPassword
            ? Redacted.value(environmentPassword)
            : randomBytes(32).toString("base64url")
      if (!password) return yield* Effect.fail(new Error("Missing server password"))
      const instanceID = randomUUID()
      const server = yield* start(
        {
          app: {
            name: process.env.SUPERCODE_CLIENT ?? SUPERCODE_ARTIFACT,
            version: SUPERCODE_VERSION,
            channel: SUPERCODE_CHANNEL,
          },
          hostname,
          port,
          cors: options.cors ?? config.cors,
          password,
          pty: { handoff },
          simulation: truthy(process.env.SUPERCODE_SIMULATE),
          database: {
            path: database,
          },
          models: {
            url: process.env.SUPERCODE_MODELS_URL,
            file: process.env.SUPERCODE_MODELS_PATH,
            fetch: Boolean(process.env.SUPERCODE_MODELS_URL) || truthy(process.env.SUPERCODE_MODELS_FETCH),
          },
          config: {
            directory: process.env.SUPERCODE_CONFIG_DIR,
            project: !truthy(
              process.env.SUPERCODE_CONFIG_PROJECT_DISABLE ?? process.env.SUPERCODE_DISABLE_PROJECT_CONFIG,
            ),
            file: process.env.SUPERCODE_CONFIG,
            content: process.env.SUPERCODE_CONFIG_CONTENT,
          },
          windows: {
            gitbash: process.env.SUPERCODE_GIT_BASH_PATH,
          },
          fs: {
            filewatcher: !truthy(
              process.env.SUPERCODE_FILEWATCHER_DISABLE ?? process.env.SUPERCODE_DISABLE_FILEWATCHER,
            ),
            fff:
              process.env.SUPERCODE_DISABLE_FFF === undefined
                ? process.platform !== "win32"
                : !truthy(process.env.SUPERCODE_DISABLE_FFF),
          },
        },
        serviceOptions === undefined
          ? undefined
          : {
              onListen: (address, shutdown) =>
                Effect.gen(function* () {
                  if (!config.password) yield* ServiceConfig.password(password)
                  return yield* ServiceRegistration.register({
                    address,
                    password,
                    id: instanceID,
                    file: serviceOptions.file,
                    shutdown,
                  })
                }),
            },
      ).pipe(
        Effect.catch((error) => {
          if (serviceOptions === undefined || port === undefined || !addressInUse(error)) return Effect.fail(error)
          return recognizeIncumbent(serviceOptions, hostname, port).pipe(
            Effect.flatMap((found) =>
              found
                ? Effect.void
                : Effect.fail(
                    new Error(
                      `Managed service port ${port} on ${hostname} is already in use by another process. ` +
                        "Configure another port with `supercode service set port <port>` and start the service again.",
                      { cause: error },
                    ),
                  ),
            ),
          )
        }),
      )
      if (server === undefined) return
      const url = HttpServer.formatAddress(server.address)
      console.log(options.mode === "stdio" ? JSON.stringify({ url }) : `server listening on ${url}`)
      if (foreground && !environmentPassword) console.log(`server password ${password}`)
      return yield* options.mode === "service"
        ? server.shutdown
        : options.mode === "stdio"
          ? waitForStdinClose()
          : Effect.never
    }).pipe(Effect.annotateLogs({ role: "server" })),
  )
})

const lockDatabase = (database: string, state: string) =>
  Effect.acquireRelease(
    Effect.tryPromise({
      try: (signal) =>
        Flock.acquire(database, { dir: path.join(state, "locks"), staleMs: 10_000, timeoutMs: 20_000, signal }),
      catch: (cause) =>
        new Error(
          `Another supercode server is already using ${database}. Stop it with \`supercode service stop\`, or connect to it instead of starting a second server.`,
          { cause },
        ),
    }).pipe(Effect.interruptible),
    (lease) => Effect.promise(() => lease.release()).pipe(Effect.ignore),
  )

const recognizeIncumbent = Effect.fnUntraced(function* (options: DiscoverOptions, hostname: string, port: number) {
  const found = yield* Service.incumbent({ ...options, url: serviceURL(hostname, port) }).pipe(
    Effect.filterOrFail((value) => value !== undefined),
    Effect.retry(Schedule.spaced("100 millis")),
    Effect.timeoutOption("15 seconds"),
  )
  return Option.isSome(found)
})

function serviceURL(hostname: string, port: number) {
  return `http://${hostname.includes(":") ? `[${hostname}]` : hostname}:${port}`
}

function truthy(value?: string) {
  return value === "1" || value?.toLowerCase() === "true"
}

function addressInUse(error: unknown): boolean {
  if (typeof error !== "object" || error === null) return false
  if ("code" in error && error.code === "EADDRINUSE") return true
  return "cause" in error && addressInUse(error.cause)
}

function waitForStdinClose() {
  return Effect.callback<void>((resume) => {
    const close = () => resume(Effect.void)
    process.stdin.once("end", close)
    process.stdin.once("close", close)
    process.stdin.resume()
    if (process.stdin.readableEnded || process.stdin.destroyed) close()
    return Effect.sync(() => {
      process.stdin.off("end", close)
      process.stdin.off("close", close)
      process.stdin.pause()
    })
  })
}
