import { deleteItemAsync, getItemAsync, setItemAsync } from "expo-secure-store"
import { Schema } from "effect"
import { RemoteAccount } from "@supercode/schema/remote-account"

/**
 * Declared as a union in both implementations so neither platform's branch is provably dead to the type checker.
 */
export type Mode = "bearer" | "cookie"
export const mode: Mode = "bearer"

// SecureStore values are capped near 2 KB, and tokens are the only thing stored here.
const key = "supercode.remote.tokens"
const decode = Schema.decodeUnknownOption(RemoteAccount.Tokens)

export async function load(): Promise<RemoteAccount.Tokens | undefined> {
  const stored = await getItemAsync(key)
  if (stored === null) return undefined
  // A value the schema does not recognize is discarded rather than trusted: a
  // stale shape costs one sign-in, a wrong one costs a confusing failure.
  const parsed = parse(stored)
  if (parsed === undefined) return undefined
  const decoded = decode(parsed)
  return decoded._tag === "None" ? undefined : decoded.value
}

export async function save(tokens: RemoteAccount.Tokens): Promise<void> {
  await setItemAsync(key, JSON.stringify(tokens))
}

export async function clear(): Promise<void> {
  await deleteItemAsync(key)
}

function parse(value: string): unknown {
  const decoded = Schema.decodeUnknownOption(Schema.fromJsonString(Schema.Unknown))(value)
  return decoded._tag === "None" ? undefined : decoded.value
}
