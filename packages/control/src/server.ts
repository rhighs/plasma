export * as ControlServer from "./server.js"

import { RemoteApi } from "@supercode/protocol/remote/api"
import { Context, Effect, Layer } from "effect"
import { HttpEffect, HttpMiddleware, HttpRouter, HttpServer } from "effect/unstable/http"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Accounts, layer as accountsLayer } from "./accounts.js"
import { ControlConfig } from "./config.js"
import { Database } from "./db.js"
import { handlers, RuntimeInfo } from "./handlers.js"
import { Identity, layer as identityLayer } from "./identity.js"
import { Machines, layer as machinesLayer } from "./machines.js"
import { Pairing, layer as pairingLayer } from "./pairing.js"
import { Status } from "./status.js"

/** The routed application, before any platform services are attached. */
export const api = HttpApiBuilder.layer(RemoteApi, { openapiPath: "/openapi.json" }).pipe(
  Layer.provide(handlers),
  Layer.provideMerge(HttpRouter.layer),
)

/**
 * Browsers reach the control plane same-origin in production (the web build is
 * served by this container) and from a dev server on localhost locally.
 * Nothing else may make a cross-origin call: an access token carried in a
 * cookie is exactly the shape a CSRF attack targets.
 */
function allowsOrigin(origin: string | undefined, publicBaseUrl: string) {
  if (origin === undefined) return false
  const normalized = origin.replace(/\/+$/, "")
  return (
    normalized === publicBaseUrl || normalized === "http://localhost:8080" || normalized === "http://127.0.0.1:8080"
  )
}

function version() {
  return process.env.SOURCE_COMMIT ?? process.env.SUPERCODE_VERSION ?? "dev"
}

/** Builds the full service graph for one configuration. */
export function makeAppLayer(settings: ControlConfig.Info) {
  const database = Database.layer(settings.databaseUrl)
  const identity = identityLayer.pipe(Layer.provide(database))
  return Layer.mergeAll(
    database,
    ControlConfig.layer(settings),
    Status.layer,
    Layer.succeed(RuntimeInfo, RuntimeInfo.of({ version: version(), started: Date.now() })),
    identity,
    accountsLayer(settings).pipe(Layer.provide(database)),
    machinesLayer(settings).pipe(Layer.provide(database), Layer.provide(identity)),
    pairingLayer(settings).pipe(Layer.provide(database), Layer.provide(identity)),
  )
}

/**
 * Migrates, binds, and serves until the surrounding scope closes.
 *
 * The HTTP layer is built eagerly and served through the runtime's own server
 * rather than a Node listener: this service is Bun-deployed, and the same
 * server will host the machine socket in U3, which needs the runtime's
 * WebSocket support rather than a Node upgrade path.
 */
export const serve = Effect.fnUntraced(function* (
  settings: ControlConfig.Info,
  onListen?: (url: string) => Effect.Effect<void>,
) {
  const db = yield* Database.Service
  const status = yield* Status.Service

  const applied = yield* db.migrate
  if (applied.applied.length > 0) yield* Effect.logInfo(`Applied migrations: ${applied.applied.join(", ")}`)

  const context = yield* Layer.build(api.pipe(Layer.provide(HttpServer.layerServices)))
  const fetch = Context.get(context, HttpRouter.HttpRouter)
    .asHttpEffect()
    .pipe(
      HttpMiddleware.cors({
        allowedOrigins: (origin) => allowsOrigin(origin, settings.publicBaseUrl),
        maxAge: 86_400,
      }),
      HttpEffect.toWebHandlerWith(context),
    )

  // Readiness is published before the socket accepts traffic so the first probe
  // after a rollout already sees a migrated service.
  yield* status.ready

  const server = Bun.serve({
    hostname: settings.hostname,
    port: settings.port,
    // Bun hands the handler a second `server` argument; the Effect web handler
    // takes only the request.
    fetch: (request) => fetch(request),
    // Long-lived streams and (from U3) sockets idle between events; the
    // application keepalive is what detects a dead peer, not this timer.
    idleTimeout: 120,
  })
  yield* Effect.addFinalizer(() => Effect.promise(() => server.stop(true)).pipe(Effect.orDie))
  const bound = server.url.toString()
  if (onListen) yield* onListen(bound)
  yield* Effect.logInfo(`Remote control plane listening on ${bound}`)

  yield* Effect.never
  return bound
})

export { Accounts, Identity, Machines, Pairing }
