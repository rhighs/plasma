import { Config } from "effect"
import { SELF_RELOAD_STATE } from "./self-reload"

const privateVariables = new Set([
  "SUPERCODE_PASSWORD",
  SELF_RELOAD_STATE,
  "SUPERCODE_SELF_RELOAD_GENERATION",
  "SUPERCODE_ROUTE",
  "SUPERCODE_FAST_BOOT",
])

// Every environment variable the CLI reads, in one place. Consumers yield
// these instead of touching process.env so the full surface stays visible,
// typed, and redacted where secret.

// The supercode server password: sent by clients connecting to an explicit
// --server, and adopted by a manually run or standalone server.
export const password = Config.redacted("SUPERCODE_PASSWORD").pipe(Config.withDefault(undefined))

export function session(environment = process.env) {
  return Object.fromEntries(
    Object.entries(environment).filter(
      (entry): entry is [string, string] => entry[1] !== undefined && !privateVariables.has(entry[0]),
    ),
  )
}

export * as Env from "./env"
