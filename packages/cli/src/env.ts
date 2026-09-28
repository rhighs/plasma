import { Config } from "effect"

// Every environment variable the CLI reads, in one place. Consumers yield
// these instead of touching process.env so the full surface stays visible,
// typed, and redacted where secret.

// The supercode server password: sent by clients connecting to an explicit
// --server, and adopted by a manually run or standalone server.
export const password = Config.redacted("SUPERCODE_PASSWORD").pipe(Config.withDefault(undefined))

export function session() {
  return Object.fromEntries(
    Object.entries(process.env).filter(
      (entry): entry is [string, string] =>
        entry[1] !== undefined && entry[0] !== "SUPERCODE_PASSWORD",
    ),
  )
}

export * as Env from "./env"
