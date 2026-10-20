#!/usr/bin/env bun

import { NodeRuntime, NodeServices } from "@effect/platform-node"
import { Cause, Effect } from "effect"
import { getErrorReported } from "effect/Runtime"
import { Commands } from "./commands/commands"
import { Runtime } from "./framework/runtime"
import { Observability } from "@supercode/util/observability"
import { SUPERCODE_ARTIFACT, SUPERCODE_CHANNEL, SUPERCODE_LOCAL, SUPERCODE_VERSION } from "./version"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Global } from "@supercode/util/global"
import { AppProcess } from "@supercode/util/process"
import { Config } from "./config"
import { Npm } from "@supercode/util/npm"
import { Heap } from "./heap"
import { CpuProfile } from "./cpu-profile"

if (process.env.SUPERCODE_SSH_ASKPASS_PORT) {
  const { askpass } = await import("./ssh-askpass")
  process.exit(await Effect.runPromise(askpass.pipe(Effect.provide(NodeServices.layer))))
}

const Handlers = Runtime.handlers(Commands, {
  $: () => import("./commands/handlers/default"),
  api: () => import("./commands/handlers/api"),
  auth: {
    list: () => import("./commands/handlers/auth/list"),
    login: () => import("./commands/handlers/auth/login"),
    logout: () => import("./commands/handlers/auth/logout"),
    switch: () => import("./commands/handlers/auth/switch"),
  },
  debug: {
    agents: () => import("./commands/handlers/debug/agents"),
    config: () => import("./commands/handlers/debug/config"),
    paths: () => import("./commands/handlers/debug/paths"),
  },
  db: {
    vacuum: () => import("./commands/handlers/db/vacuum"),
  },
  mcp: {
    list: () => import("./commands/handlers/mcp/list"),
    add: () => import("./commands/handlers/mcp/add"),
    auth: () => import("./commands/handlers/mcp/auth"),
    logout: () => import("./commands/handlers/mcp/logout"),
  },
  csp: {
    list: () => import("./commands/handlers/csp/list"),
    add: () => import("./commands/handlers/csp/add"),
    remove: () => import("./commands/handlers/csp/remove"),
  },
  plugin: {
    list: () => import("./commands/handlers/plugin/list"),
    add: () => import("./commands/handlers/plugin/add"),
    check: () => import("./commands/handlers/plugin/check"),
    update: () => import("./commands/handlers/plugin/update"),
    remove: () => import("./commands/handlers/plugin/remove"),
  },
  extension: {
    list: () => import("./commands/handlers/extension/list"),
    install: () => import("./commands/handlers/extension/install"),
    update: () => import("./commands/handlers/extension/update"),
    enable: () => import("./commands/handlers/extension/enable"),
    disable: () => import("./commands/handlers/extension/disable"),
    grant: () => import("./commands/handlers/extension/grant"),
    revoke: () => import("./commands/handlers/extension/revoke"),
    uninstall: () => import("./commands/handlers/extension/uninstall"),
  },
  skills: {
    install: () => import("./commands/handlers/skills/install"),
    list: () => import("./commands/handlers/skills/list"),
    remove: () => import("./commands/handlers/skills/remove"),
  },
  models: () => import("./commands/handlers/models"),
  run: () => import("./commands/handlers/run"),
  reload: () => import("./commands/handlers/reload"),
  session: {
    list: () => import("./commands/handlers/session/list"),
    delete: () => import("./commands/handlers/session/delete"),
    prune: () => import("./commands/handlers/session/prune"),
    rename: () => import("./commands/handlers/session/rename"),
    export: () => import("./commands/handlers/session/export"),
    import: () => import("./commands/handlers/session/import"),
  },
  service: {
    start: () => import("./commands/handlers/service/start"),
    restart: () => import("./commands/handlers/service/restart"),
    status: () => import("./commands/handlers/service/status"),
    stop: () => import("./commands/handlers/service/stop"),
    install: () => import("./commands/handlers/service/install"),
    uninstall: () => import("./commands/handlers/service/uninstall"),
    get: () => import("./commands/handlers/service/get"),
    set: () => import("./commands/handlers/service/set"),
    unset: () => import("./commands/handlers/service/unset"),
  },
  serve: () => import("./commands/handlers/serve"),
  remote: {
    pair: () => import("./commands/handlers/remote/pair"),
    connect: () => import("./commands/handlers/remote/connect"),
    status: () => import("./commands/handlers/remote/status"),
    unpair: () => import("./commands/handlers/remote/unpair"),
  },
})

Effect.gen(function* () {
  yield* Heap.listen
  yield* CpuProfile.listen
  const runFork = Effect.runForkWith(yield* Effect.context<never>())
  const uncaughtException = (cause: Error, origin: "uncaughtException" | "unhandledRejection") => {
    runFork(Effect.logError("uncaught exception", { cause, origin }))
  }
  const unhandledRejection = (cause: unknown) => {
    runFork(Effect.logError("unhandled rejection", { cause }))
  }
  process.on("uncaughtException", uncaughtException)
  process.on("unhandledRejection", unhandledRejection)
  yield* Effect.addFinalizer(() =>
    Effect.sync(() => {
      process.off("uncaughtException", uncaughtException)
      process.off("unhandledRejection", unhandledRejection)
    }),
  )
  yield* Effect.logInfo("cli starting", {
    version: SUPERCODE_VERSION,
    channel: SUPERCODE_CHANNEL,
    local: SUPERCODE_LOCAL,
    args: process.argv.slice(2),
  })
  return yield* Runtime.run(Commands, Handlers, { version: SUPERCODE_VERSION })
}).pipe(
  Effect.catchCause((cause) =>
    Effect.logError("cli process failed", {
      cause,
      args: process.argv.slice(2),
    }).pipe(Effect.andThen(Effect.failCause(cause))),
  ),
  Effect.annotateLogs({ role: "cli" }),
  Effect.provide(Config.layer),
  Effect.provide(
    LayerNode.compile(LayerNode.group([Global.node, AppProcess.node, Npm.node]), {
      replacements: [
        Global.node.replace(
          Global.layerWith(process.env.SUPERCODE_CONFIG_DIR ? { config: process.env.SUPERCODE_CONFIG_DIR } : {}),
        ),
      ],
    }),
  ),
  Effect.provide(
    Observability.layer({
      endpoint: process.env.OTEL_EXPORTER_OTLP_ENDPOINT,
      headers: process.env.OTEL_EXPORTER_OTLP_HEADERS,
      client: process.env.SUPERCODE_CLIENT ?? SUPERCODE_ARTIFACT,
      version: SUPERCODE_VERSION,
      channel: SUPERCODE_CHANNEL,
    }),
  ),
  Effect.provide(NodeServices.layer),
  Effect.scoped,
  Effect.tap(() => Effect.sync(() => process.exit(process.exitCode ?? 0))),
  // runMain's default reporter logs the fatal cause to stdout. Write it to stderr instead: the
  // desktop and `Service.ensure` only capture stderr from `serve --service`, so this is the only
  // channel through which a startup failure's reason reaches the user.
  Effect.tapCause((cause) =>
    Effect.sync(() => {
      if (Cause.hasInterruptsOnly(cause)) return
      if (!getErrorReported(Cause.squash(cause))) return
      process.stderr.write(Cause.pretty(cause) + "\n")
    }),
  ),
  NodeRuntime.runMain({ disableErrorReporting: true }),
)
