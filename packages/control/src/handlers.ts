import { RemoteApi } from "@supercode/protocol/remote/api"
import { ConflictError, UnauthorizedError } from "@supercode/protocol/errors"
import { Context, DateTime, Effect, Layer } from "effect"
import { HttpServerRequest } from "effect/unstable/http"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Accounts } from "./accounts.js"
import { Auth } from "./auth.js"
import { ControlConfig } from "./config.js"
import { Database } from "./db.js"
import { ClientSocket } from "./client-socket.js"
import { Google } from "./google.js"
import { Machines } from "./machines.js"
import { Pairing } from "./pairing.js"
import { Registry } from "./registry.js"
import { MachineSocket } from "./socket.js"
import { RateLimit } from "./ratelimit.js"
import { Status } from "./status.js"

/** Build-time identity of this process, surfaced by the liveness probe. */
export class RuntimeInfo extends Context.Service<
  RuntimeInfo,
  { readonly version: string; readonly started: number }
>()("@supercode/control/RuntimeInfo") {}

/** Every declared error type must be reachable from the handler that raises it. */
export const unusedErrors = { ConflictError, UnauthorizedError } as const

const headersOf = Effect.gen(function* () {
  const request = yield* HttpServerRequest.HttpServerRequest
  return { authorization: request.headers.authorization, cookie: request.headers.cookie }
})

/**
 * The caller's address as the proxy saw it. Behind Coolify's reverse proxy the
 * socket address is always the proxy, so `x-forwarded-for` is the only useful
 * signal — and a spoofed value only moves the caller between rate-limit
 * buckets, which is why trusting it is acceptable here.
 */
export const forwardedAddress = (value: string | undefined) => value?.split(",")[0]?.trim() || "unknown"

const clientAddress = Effect.gen(function* () {
  const request = yield* HttpServerRequest.HttpServerRequest
  return forwardedAddress(request.headers["x-forwarded-for"])
})

/** Resolves the caller, or fails with the endpoint's declared UnauthorizedError. */
const authorize = Effect.gen(function* () {
  const accounts = yield* Accounts.Service
  const settings = yield* ControlConfig.Service
  const headers = yield* headersOf
  return yield* Auth.resolve(accounts, settings.sessionSecret, headers)
})

const HealthHandler = HttpApiBuilder.group(RemoteApi, "remote.health", (handlers) =>
  Effect.gen(function* () {
    const status = yield* Status.Service
    const db = yield* Database.Service
    const runtime = yield* RuntimeInfo
    return handlers
      .handle("health.live", () =>
        Effect.succeed({
          status: "ok" as const,
          version: runtime.version,
          started: DateTime.makeUnsafe(runtime.started),
        }),
      )
      .handle("health.ready", () =>
        Effect.gen(function* () {
          const probe = yield* db.probe
          const state = yield* status.current
          return {
            status: state.type,
            database: probe.connected ? ("connected" as const) : ("unreachable" as const),
            migrations: probe.current ? ("current" as const) : ("pending" as const),
            schema_version: probe.schemaVersion,
            checked: DateTime.makeUnsafe(Date.now()),
          }
        }),
      )
  }),
)

const AccountHandler = HttpApiBuilder.group(RemoteApi, "remote.account", (handlers) =>
  Effect.gen(function* () {
    const accounts = yield* Accounts.Service
    const google = yield* Google.Service
    const db = yield* Database.Service
    return handlers
      .handle(
        "account.register",
        Effect.fn(function* (ctx) {
          const address = yield* clientAddress
          yield* RateLimit.take(db, "register", address, RateLimit.register)
          const issued = yield* accounts.register(ctx.payload)
          return { account: issued.account, tokens: issued.tokens }
        }),
      )
      .handle(
        "account.login",
        Effect.fn(function* (ctx) {
          const address = yield* clientAddress
          yield* RateLimit.take(db, "login:address", address, RateLimit.loginByAddress)
          yield* RateLimit.take(db, "login:email", ctx.payload.email.toLowerCase(), RateLimit.loginByEmail)
          const issued = yield* accounts.login(ctx.payload)
          return { account: issued.account, tokens: issued.tokens }
        }),
      )
      .handle(
        "account.refresh",
        Effect.fn(function* (ctx) {
          const issued = yield* accounts.refresh(ctx.payload)
          return { tokens: issued.tokens }
        }),
      )
      .handle(
        "account.google.start",
        Effect.fn(function* (ctx) {
          const address = yield* clientAddress
          yield* RateLimit.take(db, "google:start", address, RateLimit.googleStart)
          return yield* google.start(ctx.payload)
        }),
      )
      .handle(
        "account.google.exchange",
        Effect.fn(function* (ctx) {
          const address = yield* clientAddress
          yield* RateLimit.take(db, "google:exchange", address, RateLimit.googleExchange)
          const issued = yield* google.exchange(ctx.payload)
          return { account: issued.account, tokens: issued.tokens }
        }),
      )
  }),
)

const AccountSessionHandler = HttpApiBuilder.group(RemoteApi, "remote.account.session", (handlers) =>
  Effect.gen(function* () {
    const accounts = yield* Accounts.Service
    const clients = yield* ClientSocket.Service
    return handlers
      .handle(
        "account.me",
        Effect.fn(function* () {
          const principal = yield* authorize
          return yield* accounts.me(principal.accountID)
        }),
      )
      .handle(
        "account.session.list",
        Effect.fn(function* () {
          const principal = yield* authorize
          return { data: yield* accounts.sessions(principal.accountID) }
        }),
      )
      .handle(
        "account.session.revoke",
        Effect.fn(function* (ctx) {
          const principal = yield* authorize
          yield* accounts.revokeSession(principal.accountID, ctx.params.id)
          // A revoked device must not keep its stream. This is deliberately
          // best-effort in the other direction: closing sockets even when the
          // session was already revoked costs nothing.
          yield* clients.revokeSession(ctx.params.id, "device revoked")
        }),
      )
      .handle(
        "account.logout",
        Effect.fn(function* () {
          const principal = yield* authorize
          yield* accounts.logout(principal.loginSessionID)
          yield* clients.revokeSession(principal.loginSessionID, "signed out")
        }),
      )
  }),
)

const PairingHandler = HttpApiBuilder.group(RemoteApi, "remote.pairing", (handlers) =>
  Effect.gen(function* () {
    const pairing = yield* Pairing.Service
    const db = yield* Database.Service
    return handlers
      .handle(
        "pairing.start",
        Effect.fn(function* (ctx) {
          const address = yield* clientAddress
          yield* RateLimit.take(db, "pairing:start", address, RateLimit.pairingStart)
          return yield* pairing.start(ctx.payload)
        }),
      )
      .handle(
        "pairing.poll",
        Effect.fn(function* (ctx) {
          const address = yield* clientAddress
          yield* RateLimit.take(db, "pairing:poll", address, RateLimit.pairingPoll)
          return yield* pairing.poll(ctx.payload)
        }),
      )
  }),
)

const PairingApprovalHandler = HttpApiBuilder.group(RemoteApi, "remote.pairing.approval", (handlers) =>
  Effect.gen(function* () {
    const pairing = yield* Pairing.Service
    return handlers
      .handle(
        "pairing.preview",
        Effect.fn(function* (ctx) {
          yield* authorize
          return yield* pairing.preview(ctx.params.userCode)
        }),
      )
      .handle(
        "pairing.approve",
        Effect.fn(function* (ctx) {
          const principal = yield* authorize
          return yield* pairing.approve(principal.accountID, ctx.payload)
        }),
      )
  }),
)

const MachineHandler = HttpApiBuilder.group(RemoteApi, "remote.machine", (handlers) =>
  Effect.gen(function* () {
    const machines = yield* Machines.Service
    const sockets = yield* MachineSocket.Service
    const clients = yield* ClientSocket.Service
    const registry = yield* Registry.Service
    return handlers
      .handle(
        "machine.list",
        Effect.fn(function* () {
          const principal = yield* authorize
          return { data: yield* machines.list(principal.accountID) }
        }),
      )
      .handle(
        "machine.get",
        Effect.fn(function* (ctx) {
          const principal = yield* authorize
          return yield* machines.get(principal.accountID, ctx.params.id)
        }),
      )
      .handle(
        "machine.rename",
        Effect.fn(function* (ctx) {
          const principal = yield* authorize
          return yield* machines.rename(principal.accountID, ctx.params.id, ctx.payload.name)
        }),
      )
      .handle(
        "machine.workspace.list",
        Effect.fn(function* (ctx) {
          const principal = yield* authorize
          // Ownership is checked by the machine read, so another account sees
          // not-found rather than an empty list.
          yield* machines.get(principal.accountID, ctx.params.id)
          const registry = yield* Registry.Service
          return {
            revision: yield* registry.revision(ctx.params.id),
            data: yield* registry.workspaces(ctx.params.id),
          }
        }),
      )
      .handle(
        "machine.session.list",
        Effect.fn(function* (ctx) {
          const principal = yield* authorize
          yield* machines.get(principal.accountID, ctx.params.id)
          const registry = yield* Registry.Service
          return {
            revision: yield* registry.revision(ctx.params.id),
            data: yield* registry.sessions(ctx.params.id, ctx.query.limit ?? 50),
          }
        }),
      )
      .handle(
        "machine.revoke",
        Effect.fn(function* (ctx) {
          const principal = yield* authorize
          yield* machines.revoke(principal.accountID, ctx.params.id)
          // Revoking the credential is only half of unpairing: the live machine
          // socket has to go, every client stream for it has to end, and the
          // index it published has to stop being served as if it were current.
          yield* sockets.disconnect(ctx.params.id, "machine unpaired")
          yield* clients.revokeMachine(ctx.params.id, "machine unpaired")
          yield* registry.forget(ctx.params.id)
        }),
      )
  }),
)

const MachinePublicHandler = HttpApiBuilder.group(RemoteApi, "remote.machine.public", (handlers) =>
  Effect.gen(function* () {
    const machines = yield* Machines.Service
    const db = yield* Database.Service
    return handlers.handle(
      "machine.challenge",
      Effect.fn(function* (ctx) {
        const address = yield* clientAddress
        yield* RateLimit.take(db, "machine:challenge", address, RateLimit.challenge)
        return yield* machines.challenge(ctx.payload.public_key)
      }),
    )
  }),
)

const ClientHandler = HttpApiBuilder.group(RemoteApi, "remote.client", (handlers) =>
  Effect.gen(function* () {
    const clients = yield* ClientSocket.Service
    return handlers.handle(
      "client.ticket",
      Effect.fn(function* () {
        const principal = yield* authorize
        return yield* clients.issueTicket({
          accountID: principal.accountID,
          loginSessionID: principal.loginSessionID,
        })
      }),
    )
  }),
)

export const handlers = Layer.mergeAll(
  HealthHandler,
  AccountHandler,
  AccountSessionHandler,
  PairingHandler,
  PairingApprovalHandler,
  MachineHandler,
  MachinePublicHandler,
  ClientHandler,
)
