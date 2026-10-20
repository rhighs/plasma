import { Schema } from "effect"
import { RemoteAccount } from "@supercode/schema/remote-account"

/**
 * In memory only: the control plane sets no httpOnly cookie yet, so a refresh costs one sign-in instead of persisting a bearer token scripts can read.
 */
export type Mode = "bearer" | "cookie"
export const mode: Mode = "bearer"

let held: RemoteAccount.Tokens | undefined

const decode = Schema.decodeUnknownOption(RemoteAccount.Tokens)

export async function load(): Promise<RemoteAccount.Tokens | undefined> {
  return held
}

export async function save(tokens: RemoteAccount.Tokens): Promise<void> {
  // Round-tripped through the schema so a shape the client does not understand
  // fails here rather than somewhere far from the cause.
  const decoded = decode(tokens)
  held = decoded._tag === "None" ? undefined : decoded.value
}

export async function clear(): Promise<void> {
  held = undefined
}
