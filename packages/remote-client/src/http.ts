export * as Http from "./http.js"

import { RemoteApi } from "@supercode/protocol/remote/api"
import { Effect, Layer } from "effect"
import { FetchHttpClient, HttpClient, HttpClientRequest } from "effect/unstable/http"
import { HttpApiClient } from "effect/unstable/httpapi"

/**
 * The typed control-plane HTTP client.
 *
 * The contract is the shared `RemoteApi` and the client is derived from it at
 * runtime. The generated promise client in `@supercode/client` is generated for
 * the local server's `ClientApi` and exposes no remote entrypoint, so this uses
 * the same runtime mechanism the generated *effect* client wraps. A generated
 * remote client would replace this module; until one exists, deriving the
 * client from the contract keeps every path, payload and decoded response tied
 * to what the control plane actually serves.
 *
 * Requests are executed through `FetchHttpClient`, which means they are global
 * `fetch` calls in React DOM and React Native alike, and failures reject with
 * the tagged errors the contract declares (`UnauthorizedError` on a 401, and so
 * on) rather than with a generic transport error.
 */

export type Raw = HttpApiClient.ForApi<typeof RemoteApi>

export type Endpoint<Group extends keyof Raw, Name extends keyof Raw[Group]> = Raw[Group][Name] extends (
  request: infer Request,
) => Effect.Effect<infer A, infer _E, never>
  ? (request: Request, options?: RequestOptions) => Promise<A>
  : never

export interface RequestOptions {
  /** Aborts the request. TanStack Query passes its own signal here. */
  readonly signal?: AbortSignal
}

export interface Options {
  readonly baseUrl: string
  /**
   * Bearer token for native clients. The web build carries the access token in
   * an httpOnly cookie instead and passes `credentials: "include"`.
   */
  readonly token?: () => string | undefined
  readonly credentials?: RequestInit["credentials"]
  /** A platform fetch — `expo/fetch`, a test double — where the global one is not the one to use. */
  readonly fetch?: typeof globalThis.fetch
}

export interface Client {
  readonly health: {
    readonly live: Endpoint<"remote.health", "health.live">
    readonly ready: Endpoint<"remote.health", "health.ready">
  }
  readonly account: {
    readonly register: Endpoint<"remote.account", "account.register">
    readonly login: Endpoint<"remote.account", "account.login">
    readonly refresh: Endpoint<"remote.account", "account.refresh">
    /** Google sign-in: the app opens `start`'s URL in the system browser. */
    readonly google: {
      readonly start: Endpoint<"remote.account", "account.google.start">
      readonly exchange: Endpoint<"remote.account", "account.google.exchange">
    }
    readonly me: Endpoint<"remote.account.session", "account.me">
    readonly sessions: {
      readonly list: Endpoint<"remote.account.session", "account.session.list">
      readonly revoke: Endpoint<"remote.account.session", "account.session.revoke">
    }
    readonly logout: Endpoint<"remote.account.session", "account.logout">
  }
  readonly pairing: {
    readonly start: Endpoint<"remote.pairing", "pairing.start">
    readonly poll: Endpoint<"remote.pairing", "pairing.poll">
    readonly preview: Endpoint<"remote.pairing.approval", "pairing.preview">
    readonly approve: Endpoint<"remote.pairing.approval", "pairing.approve">
  }
  readonly machines: {
    readonly list: Endpoint<"remote.machine", "machine.list">
    readonly get: Endpoint<"remote.machine", "machine.get">
    readonly rename: Endpoint<"remote.machine", "machine.rename">
    readonly workspaces: Endpoint<"remote.machine", "machine.workspace.list">
    readonly sessions: Endpoint<"remote.machine", "machine.session.list">
    readonly revoke: Endpoint<"remote.machine", "machine.revoke">
  }
  readonly client: {
    /** Mints the single-use ticket the client socket authenticates with. */
    readonly ticket: Endpoint<"remote.client", "client.ticket">
  }
}

export function make(options: Options): Client {
  const raw = Effect.runSync(
    HttpApiClient.make(RemoteApi, {
      baseUrl: options.baseUrl,
      transformClient: (client) => authorize(client, options.token),
    }).pipe(Effect.provide(fetchLayer(options))),
  )
  const call =
    <A, E>(effect: Effect.Effect<A, E, never>) =>
    (requestOptions?: RequestOptions): Promise<A> =>
      Effect.runPromise(effect, requestOptions)

  return {
    health: {
      live: (request, requestOptions) => call(raw["remote.health"]["health.live"](request))(requestOptions),
      ready: (request, requestOptions) => call(raw["remote.health"]["health.ready"](request))(requestOptions),
    },
    account: {
      register: (request, requestOptions) => call(raw["remote.account"]["account.register"](request))(requestOptions),
      login: (request, requestOptions) => call(raw["remote.account"]["account.login"](request))(requestOptions),
      refresh: (request, requestOptions) => call(raw["remote.account"]["account.refresh"](request))(requestOptions),
      google: {
        start: (request, requestOptions) =>
          call(raw["remote.account"]["account.google.start"](request))(requestOptions),
        exchange: (request, requestOptions) =>
          call(raw["remote.account"]["account.google.exchange"](request))(requestOptions),
      },
      me: (request, requestOptions) => call(raw["remote.account.session"]["account.me"](request))(requestOptions),
      sessions: {
        list: (request, requestOptions) =>
          call(raw["remote.account.session"]["account.session.list"](request))(requestOptions),
        revoke: (request, requestOptions) =>
          call(raw["remote.account.session"]["account.session.revoke"](request))(requestOptions),
      },
      logout: (request, requestOptions) =>
        call(raw["remote.account.session"]["account.logout"](request))(requestOptions),
    },
    pairing: {
      start: (request, requestOptions) => call(raw["remote.pairing"]["pairing.start"](request))(requestOptions),
      poll: (request, requestOptions) => call(raw["remote.pairing"]["pairing.poll"](request))(requestOptions),
      preview: (request, requestOptions) =>
        call(raw["remote.pairing.approval"]["pairing.preview"](request))(requestOptions),
      approve: (request, requestOptions) =>
        call(raw["remote.pairing.approval"]["pairing.approve"](request))(requestOptions),
    },
    machines: {
      list: (request, requestOptions) => call(raw["remote.machine"]["machine.list"](request))(requestOptions),
      get: (request, requestOptions) => call(raw["remote.machine"]["machine.get"](request))(requestOptions),
      rename: (request, requestOptions) => call(raw["remote.machine"]["machine.rename"](request))(requestOptions),
      workspaces: (request, requestOptions) =>
        call(raw["remote.machine"]["machine.workspace.list"](request))(requestOptions),
      sessions: (request, requestOptions) =>
        call(raw["remote.machine"]["machine.session.list"](request))(requestOptions),
      revoke: (request, requestOptions) => call(raw["remote.machine"]["machine.revoke"](request))(requestOptions),
    },
    client: {
      ticket: (request, requestOptions) => call(raw["remote.client"]["client.ticket"](request))(requestOptions),
    },
  }
}

/** Attaches a fresh bearer token to every request, when the caller holds one. */
function authorize(client: HttpClient.HttpClient, token: Options["token"]): HttpClient.HttpClient {
  if (token === undefined) return client
  return HttpClient.mapRequest(client, (request) => {
    const value = token()
    return value === undefined ? request : HttpClientRequest.bearerToken(request, value)
  })
}

/**
 * The fetch implementation to use, and the default options the browser build
 * needs — a cookie the control plane sets is only sent when the request asks
 * for it, and the caller knows which platform it is running on.
 */
function fetchLayer(options: Options): Layer.Layer<HttpClient.HttpClient> {
  const fetch = options.fetch
  const credentials = options.credentials
  if (fetch === undefined && credentials === undefined) return FetchHttpClient.layer
  return Layer.provide(
    FetchHttpClient.layer,
    Layer.mergeAll(
      fetch === undefined ? Layer.empty : Layer.succeed(FetchHttpClient.Fetch, fetch),
      credentials === undefined
        ? Layer.empty
        : Layer.succeed(FetchHttpClient.RequestInit, { credentials } satisfies RequestInit),
    ),
  )
}
