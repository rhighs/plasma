export * as ControlConfig from "./config.js"

import { Context, Effect, Layer, Schema } from "effect"

/**
 * The control plane is configured by environment only. It has no config file:
 * it is deployed as a container, and a file would be one more thing to keep in
 * sync with the environment that actually runs it.
 */

/** Google client credentials plus the policy that decides who may sign in. */
export interface GoogleConfig {
  readonly clientID: string
  readonly clientSecret: string
  /**
   * The domains a Google account may belong to. An empty list denies everyone:
   * Google sign-in can create accounts, so a half-configured deployment must
   * fail closed rather than hand out access.
   */
  readonly allowedDomains: ReadonlyArray<string>
  /** How long a started sign-in stays claimable, in seconds. */
  readonly flowTtlSeconds: number
  /** The app's custom-scheme callback, e.g. `supercode://remote/google`. */
  readonly appRedirectURI: string
  /** Where Google returns the browser: always this deployment's own callback. */
  readonly callbackURI: string
}

/**
 * Where Google sends the browser back. The deployment registers
 * `${PUBLIC_BASE_URL}${googleCallbackPath}` in the Google Cloud console. The
 * route answers with a redirect rather than JSON, so it is served beside the
 * API router.
 */
export const googleCallbackPath = "/api/remote/account/google/callback"

export interface Info {
  readonly databaseUrl: string
  readonly publicBaseUrl: string
  readonly sessionSecret: string
  readonly hostname: string
  readonly port: number
  readonly pairingTtlSeconds: number
  readonly accessTokenTtlSeconds: number
  readonly refreshTokenTtlDays: number
  /** Absent when the deployment has no Google client credentials; sign-in is then off. */
  readonly google?: GoogleConfig
}

export class ConfigError extends Schema.TaggedError<ConfigError>()("ControlConfigError", {
  message: Schema.String,
  variables: Schema.Array(Schema.String),
}) {}

const defaults = {
  hostname: "127.0.0.1",
  port: 3000,
  pairingTtlSeconds: 600,
  accessTokenTtlSeconds: 900,
  refreshTokenTtlDays: 30,
  googleFlowTtlSeconds: 600,
  googleAppRedirectURI: "supercode://remote/google",
} as const

/** The smallest secret we will accept; short secrets are a deployment mistake, not a preference. */
export const minimumSecretLength = 32

/**
 * The domains a Google account may belong to, parsed from `GOOGLE_ALLOWED_DOMAINS`
 * (comma-separated, a leading `@` tolerated). Matching happens on the part after
 * the last `@`, because the local part may legally contain one.
 */
export function allowedGoogleDomains(raw: string | undefined): ReadonlyArray<string> {
  return (raw ?? "")
    .split(",")
    .map((domain) => domain.trim().toLowerCase().replace(/^@/, ""))
    .filter(Boolean)
}

export function load(env: Record<string, string | undefined> = process.env): Effect.Effect<Info, ConfigError> {
  return Effect.gen(function* () {
    const required = (name: "DATABASE_URL" | "PUBLIC_BASE_URL" | "SESSION_SECRET"): string => (env[name] ?? "").trim()
    const databaseUrl = required("DATABASE_URL")
    const publicBaseUrlValue = required("PUBLIC_BASE_URL")
    const sessionSecret = required("SESSION_SECRET")
    const missing = ["DATABASE_URL", "PUBLIC_BASE_URL", "SESSION_SECRET"].filter(
      (name) => (env[name] ?? "").trim() === "",
    )
    if (missing.length > 0)
      return yield* Effect.fail(
        new ConfigError({ message: `Missing required environment: ${missing.join(", ")}`, variables: missing }),
      )

    if (sessionSecret.length < minimumSecretLength)
      return yield* Effect.fail(
        new ConfigError({
          message: `SESSION_SECRET must be at least ${minimumSecretLength} characters`,
          variables: ["SESSION_SECRET"],
        }),
      )

    const publicBaseUrl = publicBaseUrlValue.replace(/\/+$/, "")
    yield* Effect.try({
      try: () => new URL(publicBaseUrl),
      catch: () =>
        new ConfigError({
          message: "PUBLIC_BASE_URL must be an absolute URL, for example https://remote.example.com",
          variables: ["PUBLIC_BASE_URL"],
        }),
    })

    const invalid: string[] = []
    const int = (name: string, fallback: number, raw: string | undefined) => {
      if (raw === undefined || raw.trim() === "") return fallback
      const value = Number(raw)
      if (!Number.isSafeInteger(value) || value <= 0) {
        invalid.push(name)
        return fallback
      }
      return value
    }

    const hostname = (env.HOSTNAME ?? defaults.hostname).trim()
    const port = int("PORT", defaults.port, env.PORT)
    const pairingTtlSeconds = int("PAIRING_TTL_SECONDS", defaults.pairingTtlSeconds, env.PAIRING_TTL_SECONDS)
    const accessTokenTtlSeconds = int(
      "ACCESS_TOKEN_TTL_SECONDS",
      defaults.accessTokenTtlSeconds,
      env.ACCESS_TOKEN_TTL_SECONDS,
    )
    const refreshTokenTtlDays = int("REFRESH_TOKEN_TTL_DAYS", defaults.refreshTokenTtlDays, env.REFRESH_TOKEN_TTL_DAYS)

    // Configured-or-absent, never half-present: a client id without its secret
    // would be discovered at the callback, after the user has already been
    // sent to Google, instead of at boot where the deployment can be fixed.
    const googleID = (env.AUTH_GOOGLE_ID ?? "").trim()
    const googleSecret = (env.AUTH_GOOGLE_SECRET ?? "").trim()
    if ((googleID === "") !== (googleSecret === ""))
      return yield* Effect.fail(
        new ConfigError({
          message: "AUTH_GOOGLE_ID and AUTH_GOOGLE_SECRET must be set together",
          variables: ["AUTH_GOOGLE_ID", "AUTH_GOOGLE_SECRET"],
        }),
      )
    const googleFlowTtlSeconds = int(
      "GOOGLE_FLOW_TTL_SECONDS",
      defaults.googleFlowTtlSeconds,
      env.GOOGLE_FLOW_TTL_SECONDS,
    )
    // Compose passes an empty string when the variable is not set at all, so
    // empty means "use the default" here, like the numeric variables above.
    const configuredRedirect = (env.GOOGLE_APP_REDIRECT_URI ?? "").trim()
    const googleAppRedirectURI = configuredRedirect === "" ? defaults.googleAppRedirectURI : configuredRedirect
    if (googleID !== "") {
      yield* Effect.try({
        try: () => new URL(googleAppRedirectURI),
        catch: () =>
          new ConfigError({
            message: "GOOGLE_APP_REDIRECT_URI must be an absolute URL, for example supercode://remote/google",
            variables: ["GOOGLE_APP_REDIRECT_URI"],
          }),
      })
    }

    if (invalid.length > 0)
      return yield* Effect.fail(
        new ConfigError({ message: `Invalid numeric environment: ${invalid.join(", ")}`, variables: invalid }),
      )

    return {
      databaseUrl,
      publicBaseUrl,
      sessionSecret,
      hostname,
      port,
      pairingTtlSeconds,
      accessTokenTtlSeconds,
      refreshTokenTtlDays,
      ...(googleID === ""
        ? {}
        : {
            google: {
              clientID: googleID,
              clientSecret: googleSecret,
              allowedDomains: allowedGoogleDomains(env.GOOGLE_ALLOWED_DOMAINS),
              flowTtlSeconds: googleFlowTtlSeconds,
              appRedirectURI: googleAppRedirectURI,
              callbackURI: `${publicBaseUrl}${googleCallbackPath}`,
            } satisfies GoogleConfig,
          }),
    } satisfies Info
  })
}

/**
 * The loaded configuration as a service, so handlers read it from the context
 * rather than closing over it.
 */
export class Service extends Context.Service<Service, Info>()("@supercode/control/Config") {}

export const layer = (info: Info) => Layer.succeed(Service, Service.of(info))
