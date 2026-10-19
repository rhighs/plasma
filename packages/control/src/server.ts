export * as ControlServer from "./server.js"

import { RemoteApi } from "@supercode/protocol/remote/api"
import { RemoteFrame } from "@supercode/schema/remote-frame"
import { RemoteMachine } from "@supercode/schema/remote-machine"
import { Context, Effect, Layer, Logger } from "effect"
import { HttpEffect, HttpMiddleware, HttpRouter, HttpServer } from "effect/unstable/http"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Accounts, layer as accountsLayer } from "./accounts.js"
import { Audit, layer as auditLayer } from "./audit/audit.js"
import { ControlConfig, googleCallbackPath } from "./config.js"
import { layer as dagLayer } from "./dag.js"
import { Database } from "./db.js"
import { Google, layer as googleLayer } from "./google.js"
import { forwardedAddress, handlers, RuntimeInfo } from "./handlers.js"
import { Identity, layer as identityLayer } from "./identity.js"
import { Machines, layer as machinesLayer } from "./machines.js"
import { Pairing, layer as pairingLayer } from "./pairing.js"
import { Registry, layer as registryLayer } from "./registry.js"
import { SecurityLog } from "./security/log.js"
import { MachineSocket, handlers as socketHandlers, layer as socketLayer } from "./socket.js"
import { ClientSocket, handlers as clientHandlers, layer as clientLayer } from "./client-socket.js"
import { Relay, layer as relayLayer } from "./relay.js"
import { Replay } from "./replay.js"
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

/**
 * Both kinds of connection carry an account id, so the discriminant has to be
 * explicit rather than inferred from a field that happens to be present.
 */
type ControlSocketData = { readonly kind: "pending" } | MachineSocket.SocketData | ClientSocket.ClientData

function isClientSocket(
  socket: Bun.ServerWebSocket<ControlSocketData>,
): socket is Bun.ServerWebSocket<ClientSocket.ClientData> {
  return socket.data.kind === "client"
}

function isMachineSocket(
  socket: Bun.ServerWebSocket<ControlSocketData>,
): socket is Bun.ServerWebSocket<MachineSocket.SocketData> {
  return socket.data.kind === "machine"
}

function version() {
  return process.env.SOURCE_COMMIT ?? process.env.SUPERCODE_VERSION ?? "dev"
}

/**
 * Builds the full service graph for one configuration.
 *
 * `dependencies` exists for tests: the Google verifier is the one seam that
 * would otherwise make every flow test call Google.
 */
export interface AppDependencies {
  readonly googleVerify?: Google.Verifier
}

export function makeAppLayer(settings: ControlConfig.Info, dependencies: AppDependencies = {}) {
  const database = Database.layer(settings.databaseUrl)
  const identity = identityLayer.pipe(Layer.provide(database))
  const audit = auditLayer.pipe(Layer.provide(database))
  const accounts = accountsLayer(settings).pipe(Layer.provide(database), Layer.provide(audit))
  const google = googleLayer(settings.google, { verify: dependencies.googleVerify }).pipe(
    Layer.provide(database),
    Layer.provide(accounts),
  )
  // Built once and shared: two `socketLayer.pipe(...)` values would be two
  // service instances, and the relay would then hold an empty connection map.
  const sockets = socketLayer.pipe(Layer.provide(database))
  // The relay consults the machine record for its content policy, so it takes
  // the same Machines service the read API uses.
  const machines = machinesLayer(settings).pipe(Layer.provide(database), Layer.provide(identity), Layer.provide(audit))
  return Layer.mergeAll(
    database,
    ControlConfig.layer(settings),
    Status.layer,
    Layer.succeed(RuntimeInfo, RuntimeInfo.of({ version: version(), started: Date.now() })),
    identity,
    audit,
    accounts,
    google,
    registryLayer.pipe(Layer.provide(database)),
    dagLayer.pipe(Layer.provide(database)),
    sockets,
    clientLayer,
    // The relay sends on the machine side. The client side is handed to it at
    // the call site rather than through a layer, which keeps the two sockets
    // from depending on each other.
    relayLayer.pipe(Layer.provide(sockets), Layer.provide(machines)),
    machines,
    pairingLayer(settings).pipe(Layer.provide(database), Layer.provide(identity), Layer.provide(audit)),
    // The process's only logger: structured, with a field allowlist, because a
    // trusted relay must not be able to write content to a log line.
    Logger.layer([SecurityLog.logger]),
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
  const machines = yield* Machines.Service
  const registry = yield* Registry.Service
  const sockets = yield* MachineSocket.Service
  const clients = yield* ClientSocket.Service
  const audit = yield* Audit.Service
  const relay = yield* Relay.Service
  const google = yield* Google.Service
  const replay = yield* Replay.make({
    clients,
    // The relay refuses methods outside the allowlist before anything reaches a
    // machine, and `session.messages` is in it.
    request: relay.request,
  })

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

  /**
   * The machine link. Authentication happens here, before Bun admits the
   * socket: the request carries a single-use nonce and a signature over it, and
   * the challenge is consumed whether or not the signature verifies, so a
   * captured upgrade cannot be replayed.
   */
  const upgradeMachine = async (request: Request, runtime: Bun.Server<ControlSocketData>, url: URL) => {
    const nonceID = url.searchParams.get(RemoteFrame.nonceQuery)
    const signature = url.searchParams.get(RemoteFrame.signatureQuery)
    if (nonceID === null || signature === null)
      return new Response("a nonce and signature are required", { status: 401 })

    const verified = await SecurityLog.runIsolated(
      machines.completeChallenge({ nonceID, signature }).pipe(Effect.option),
    )
    if (verified._tag === "None") return new Response("unauthorized", { status: 401 })

    const upgraded = runtime.upgrade(request, {
      data: {
        kind: "machine",
        machineID: verified.value.machineID,
        accountID: verified.value.accountID,
        name: verified.value.name,
        lastPong: Date.now(),
        heartbeat: undefined,
      },
    })
    if (!upgraded) return new Response("could not upgrade the connection", { status: 500 })
    return undefined
  }

  /**
   * The client link. A ticket rather than the access token, because a browser
   * cannot set a header on a WebSocket upgrade; the ticket is single-use and
   * short-lived, so a leaked URL is worth one connection.
   */
  const upgradeClient = async (request: Request, runtime: Bun.Server<ControlSocketData>, url: URL) => {
    const ticket = url.searchParams.get(RemoteFrame.ticketQuery)
    if (ticket === null) return new Response("a ticket is required", { status: 401 })
    const claimed = await SecurityLog.runIsolated(clients.consumeTicket(ticket))
    if (claimed === undefined) return new Response("unauthorized", { status: 401 })
    const upgraded = runtime.upgrade(request, {
      data: {
        kind: "client",
        accountID: claimed.accountID,
        loginSessionID: claimed.loginSessionID,
        label: undefined,
        subscriptions: new Set<string>(),
        anchors: new Map<string, string>(),
        holes: new Set<string>(),
        lastPong: Date.now(),
        dropped: 0,
        heartbeat: undefined,
      },
    })
    if (!upgraded) return new Response("could not upgrade the connection", { status: 500 })
    return undefined
  }

  const machineLink = socketHandlers({
    sockets,
    machines,
    registry,
    onResponse: (machineID, response) => relay.complete(machineID, response),
    onEvent: (machineID, event) => replay.event(machineID, event).pipe(Effect.asVoid),
    onRestart: (machineID) => replay.restart(machineID),
    onResync: (machineID, frame) => replay.marker(machineID, frame).pipe(Effect.asVoid),
    onGone: (machineID) =>
      Effect.all([relay.failMachine(machineID, "machine_gone"), clients.presence(machineID, "offline")], {
        discard: true,
      }),
  })

  const clientLink = clientHandlers({
    clients,
    onRequest: ({ socket, frame }) =>
      Effect.gen(function* () {
        const machine = frame.params["machine_id"]
        if (typeof machine !== "string") {
          yield* clients.send(socket, {
            t: "res",
            id: frame.id,
            ok: false,
            error: { code: "machine_required", message: "A relayed request must name a machine" },
          })
          return
        }
        // Ownership is the same check the HTTP reads use: another account's
        // machine is indistinguishable from one that does not exist.
        const owned = yield* machines.get(socket.data.accountID, RemoteMachine.ID.make(machine)).pipe(Effect.option)
        if (owned._tag === "None") {
          // A probe of another account's machine is exactly the event an audit
          // trail exists for. The record names the target but carries nothing
          // the caller sent.
          yield* audit.record({
            accountID: socket.data.accountID,
            machineID: machine,
            actor: "client",
            action: frame.method,
            target: machine,
            result: "machine_not_found",
          })
          yield* clients.send(socket, {
            t: "res",
            id: frame.id,
            ok: false,
            error: { code: "machine_not_found", message: "No such machine" },
          })
          return
        }
        const { machine_id: _machine, ...params } = frame.params
        // The relay's own failure code is carried through: a method the
        // allowlist refused, a policy refusal, and a machine that did not
        // answer are different facts, and a client that cannot tell them apart
        // cannot act on either.
        const response = yield* relay
          .request({ machineID: machine, method: frame.method, params, idem: frame.idem })
          .pipe(
            Effect.match({
              onSuccess: (answer) => ({ ...answer, id: frame.id }) satisfies RemoteFrame.Response,
              onFailure: (error) =>
                ({
                  t: "res",
                  id: frame.id,
                  ok: false,
                  error: { code: error.code, message: error.message },
                }) satisfies RemoteFrame.Response,
            }),
          )
        const session = params["sessionID"]
        yield* audit.record({
          accountID: socket.data.accountID,
          machineID: machine,
          actor: "client",
          action: frame.method,
          target: typeof session === "string" ? session : machine,
          result: response.ok ? "ok" : response.error.code,
        })
        yield* clients.send(socket, response)
      }),
    onSubscribe: ({ socket, frame }) =>
      // A subscription is a read of the machine, so it takes the same ownership
      // check as the HTTP reads. Once it passes, the anchor it carries is served
      // with the messages that follow it.
      machines.get(socket.data.accountID, RemoteMachine.ID.make(frame.machine_id)).pipe(
        Effect.asVoid,
        Effect.andThen(replay.open(socket, frame)),
        // A subscription to someone else's machine is simply not honoured; it
        // is not an error worth closing anything over.
        Effect.catchCause((cause) => Effect.logDebug("Subscription to an unowned machine", { cause })),
      ),
  })

  /**
   * The browser leg of Google sign-in. It answers with a redirect into the
   * app's custom scheme, so it is served here beside the socket upgrades
   * rather than through the JSON api router.
   */
  const googleCallback = (request: Request) =>
    SecurityLog.runIsolated(
      google.callback(new URL(request.url), forwardedAddress(request.headers.get("x-forwarded-for") ?? undefined)),
    )

  const server = Bun.serve<ControlSocketData>({
    hostname: settings.hostname,
    port: settings.port,
    // Bun hands the handler a second `server` argument; the Effect web handler
    // takes only the request.
    fetch: (request, runtime) => {
      const url = new URL(request.url)
      if (url.pathname === RemoteFrame.machineSocketPath) return upgradeMachine(request, runtime, url)
      if (url.pathname === RemoteFrame.clientSocketPath) return upgradeClient(request, runtime, url)
      if (url.pathname === googleCallbackPath) return googleCallback(request)
      return fetch(request)
    },
    // Bun allows one websocket handler set per server, so the two kinds of
    // connection share these callbacks and are told apart by their data shape.
    websocket: {
      data: { kind: "pending" },
      open(socket) {
        if (isClientSocket(socket)) return clientLink.open?.(socket)
        if (!isMachineSocket(socket)) return
        // Attach before the follow-up work: `attach` registers the connection
        // synchronously, so the window refetch below can actually reach it.
        const attached = machineLink.open?.(socket)
        // A machine coming online is presence, and the moment to serve the
        // windows that subscriptions asked for while it was away.
        const machineID = socket.data.machineID
        void SecurityLog.runIsolated(
          Effect.all([clients.presence(machineID, "online"), replay.machineOnline(machineID)], { discard: true }).pipe(
            Effect.catchCause((cause) => Effect.logWarning("Machine online handling failed", { cause })),
          ),
        ).catch(() => undefined)
        return attached
      },
      message(socket, message) {
        if (isClientSocket(socket)) return clientLink.message(socket, message)
        if (!isMachineSocket(socket)) return
        return machineLink.message?.(socket, message)
      },
      close(socket, code, reason) {
        if (isClientSocket(socket)) return clientLink.close?.(socket, code, reason)
        if (!isMachineSocket(socket)) return
        return machineLink.close?.(socket, code, reason)
      },
    },
    // Long-lived streams and sockets idle between events; the application
    // heartbeat is what detects a dead peer, not this timer.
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
