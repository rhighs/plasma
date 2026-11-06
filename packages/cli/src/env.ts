import { Config } from "effect"
import { SELF_RELOAD_STATE } from "./self-reload"

const privateVariables = new Set([
  "PLASMA_PASSWORD",
  SELF_RELOAD_STATE,
  "PLASMA_SELF_RELOAD_GENERATION",
  "PLASMA_ROUTE",
  "PLASMA_FAST_BOOT",
])

// Every environment variable the CLI reads. Consumers yield these instead of touching process.env.
// The plasma server password: sent by clients connecting to an explicit
// --server, and adopted by a manually run or standalone server.
export const password = Config.redacted("PLASMA_PASSWORD").pipe(Config.withDefault(undefined))

export function session(environment = process.env) {
  return Object.fromEntries(
    Object.entries(environment).filter(
      (entry): entry is [string, string] => entry[1] !== undefined && !privateVariables.has(entry[0]),
    ),
  )
}

export * as Env from "./env"
