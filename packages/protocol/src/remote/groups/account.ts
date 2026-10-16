import { RemoteAccount } from "@supercode/schema/remote-account"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, HttpApiSchema, OpenApi } from "effect/unstable/httpapi"
import { ConflictError, UnauthorizedError } from "../../errors.js"
import { GoogleSignInDisabledError, RateLimitedError } from "../errors.js"

const LoginSessionList = Schema.Struct({ data: Schema.Array(RemoteAccount.LoginSessionInfo) }).annotate({
  identifier: "RemoteAccount.LoginSessionList",
})

const RefreshResult = Schema.Struct({ tokens: RemoteAccount.Tokens }).annotate({
  identifier: "RemoteAccount.RefreshResult",
})

/** Unauthenticated entry points: registration, login and token refresh. */
export const AccountPublicGroup = HttpApiGroup.make("remote.account")
  .add(
    HttpApiEndpoint.post("account.register", "/api/remote/account", {
      payload: RemoteAccount.RegisterInput,
      success: RemoteAccount.RegisterResult,
      error: [ConflictError, RateLimitedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "account.register",
        summary: "Create an account",
        description: "Creates an account and returns its first token pair. Rate limited per address.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("account.login", "/api/remote/account/login", {
      payload: RemoteAccount.LoginInput,
      success: RemoteAccount.RegisterResult,
      error: [UnauthorizedError, RateLimitedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "account.login",
        summary: "Sign in",
        description:
          "Verifies credentials and opens one login session. The access token is short-lived; the refresh token is rotating and single-use.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("account.refresh", "/api/remote/account/refresh", {
      payload: RemoteAccount.RefreshInput,
      success: RefreshResult,
      error: [UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "account.refresh",
        summary: "Rotate a refresh token",
        description:
          "Consumes a refresh token and issues a new pair. Presenting an already-consumed token revokes the whole login session.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("account.google.start", "/api/remote/account/google/start", {
      payload: RemoteAccount.GoogleStartInput,
      success: RemoteAccount.GoogleStartResult,
      error: [GoogleSignInDisabledError, RateLimitedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "account.google.start",
        summary: "Start Google sign-in",
        description:
          "Binds a PKCE challenge to a single-use state and returns the Google authorization URL to open in the system browser. The app watches for the returned redirect_uri on its custom scheme.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("account.google.exchange", "/api/remote/account/google/exchange", {
      payload: RemoteAccount.GoogleExchangeInput,
      success: RemoteAccount.RegisterResult,
      error: [UnauthorizedError, ConflictError, GoogleSignInDisabledError, RateLimitedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "account.google.exchange",
        summary: "Redeem the Google sign-in handoff",
        description:
          "Verifies the PKCE verifier against the stored challenge and opens the same login session password sign-in opens. The state and the handoff code are each single-use; a mismatched verifier spends the code.",
      }),
    ),
  )
  .annotateMerge(OpenApi.annotations({ title: "account", description: "Remote account entry points." }))

/** Endpoints that require a valid access token. */
export const AccountSessionGroup = HttpApiGroup.make("remote.account.session")
  .add(
    HttpApiEndpoint.get("account.me", "/api/remote/account/me", {
      success: RemoteAccount.Info,
      error: [UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "account.me",
        summary: "Current account",
        description: "Returns the signed-in account.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.get("account.session.list", "/api/remote/account/session", {
      success: LoginSessionList,
      error: [UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "account.session.list",
        summary: "List signed-in devices",
        description: "Every login session for this account, including the caller's.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.delete("account.session.revoke", "/api/remote/account/session/:id", {
      params: { id: RemoteAccount.LoginSessionID },
      success: HttpApiSchema.NoContent,
      error: [UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "account.session.revoke",
        summary: "Revoke a signed-in device",
        description: "Revokes one login session. Its access and refresh tokens stop working and its socket is closed.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("account.logout", "/api/remote/account/logout", {
      success: HttpApiSchema.NoContent,
      error: [UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "account.logout",
        summary: "Sign out",
        description: "Revokes the caller's login session.",
      }),
    ),
  )
  .annotateMerge(OpenApi.annotations({ title: "account session", description: "Account sessions and devices." }))
