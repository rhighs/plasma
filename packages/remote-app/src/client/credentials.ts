import * as SecureStore from "expo-secure-store"
import { Schema } from "effect"
import { RemoteAccount } from "@supercode/schema/remote-account"

/**
 * Where the mobile app keeps its tokens: Keychain on iOS, Keystore-backed
 * storage on Android. Tokens only — Expo documents a practical value limit
 * around 2 KB, and no session content belongs on a device anyway.
 *
 * This is the native implementation. `credentials.web.ts` is the browser one,
 * where the control plane's httpOnly cookie is the credential and nothing is
 * readable from JavaScript.
 */
/**
 * Which credential this platform uses. Declared as the union in both
 * implementations, not inferred from the value: a literal type makes the
 * other platform's branch provably dead to the type checker, and the code
 * that consumes it has to handle whichever one it was built against.
 */
export type Mode = "bearer" | "cookie"
export const mode: Mode = "bearer"

const key = "supercode.remote.tokens"
const decode = Schema.decodeUnknownOption(RemoteAccount.Tokens)

export async function load(): Promise<RemoteAccount.Tokens | undefined> {
  const stored = await SecureStore.getItemAsync(key)
  if (stored === null) return undefined
  // A value the schema does not recognize is discarded rather than trusted: a
  // stale shape costs one sign-in, a wrong one costs a confusing failure.
  const parsed = parse(stored)
  if (parsed === undefined) return undefined
  const decoded = decode(parsed)
  return decoded._tag === "None" ? undefined : decoded.value
}

export async function save(tokens: RemoteAccount.Tokens): Promise<void> {
  await SecureStore.setItemAsync(key, JSON.stringify(tokens))
}

export async function clear(): Promise<void> {
  await SecureStore.deleteItemAsync(key)
}

function parse(value: string): unknown {
  const decoded = Schema.decodeUnknownOption(Schema.fromJsonString(Schema.Unknown))(value)
  return decoded._tag === "None" ? undefined : decoded.value
}
