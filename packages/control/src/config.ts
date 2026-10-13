export * as ControlConfig from "./config.js"

import { Context, Effect, Layer, Schema } from "effect"

/**
 * The control plane is configured by environment only. It has no config file:
 * it is deployed as a container, and a file would be one more thing to keep in
 * sync with the environment that actually runs it.
 */
export interface Info {
  readonly databaseUrl: string
  readonly publicBaseUrl: string
  readonly sessionSecret: string
  readonly hostname: string
  readonly port: number
  readonly pairingTtlSeconds: number
  readonly accessTokenTtlSeconds: number
  readonly refreshTokenTtlDays: number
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
} as const

/** The smallest secret we will accept; short secrets are a deployment mistake, not a preference. */
export const minimumSecretLength = 32

export function load(env: Record<string, string | undefined> = process.env): Effect.Effect<Info, ConfigError> {
  return Effect.gen(function* () {
    const missing = ["DATABASE_URL", "PUBLIC_BASE_URL", "SESSION_SECRET"].filter(
      (name) => (env[name] ?? "").trim() === "",
    )
    if (missing.length > 0)
      return yield* Effect.fail(
        new ConfigError({ message: `Missing required environment: ${missing.join(", ")}`, variables: missing }),
      )

    const sessionSecret = env.SESSION_SECRET!.trim()
    if (sessionSecret.length < minimumSecretLength)
      return yield* Effect.fail(
        new ConfigError({
          message: `SESSION_SECRET must be at least ${minimumSecretLength} characters`,
          variables: ["SESSION_SECRET"],
        }),
      )

    const publicBaseUrl = env.PUBLIC_BASE_URL!.trim().replace(/\/+$/, "")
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

    if (invalid.length > 0)
      return yield* Effect.fail(
        new ConfigError({ message: `Invalid numeric environment: ${invalid.join(", ")}`, variables: invalid }),
      )

    return {
      databaseUrl: env.DATABASE_URL!.trim(),
      publicBaseUrl,
      sessionSecret,
      hostname,
      port,
      pairingTtlSeconds,
      accessTokenTtlSeconds,
      refreshTokenTtlDays,
    } satisfies Info
  })
}

/**
 * The loaded configuration as a service, so handlers read it from the context
 * rather than closing over it.
 */
export class Service extends Context.Service<Service, Info>()("@supercode/control/Config") {}

export const layer = (info: Info) => Layer.succeed(Service, Service.of(info))
