import { Schema } from "effect"
import { RemoteAccount } from "@supercode/schema/remote-account"

/**
 * Where the browser keeps its credential.
 *
 * In memory, and only in memory: the control plane does not yet set an
 * httpOnly cookie on sign-in, so there is nothing for the browser to carry and
 * nothing safe to persist. A refresh therefore costs one sign-in — which is the
 * honest behaviour for a credential the server is not yet issuing, rather than
 * writing a bearer token somewhere a script can read it.
 *
 * When the control plane sets and clears the cookie, this becomes the credential
 * of record and nothing in the page holds a token at all.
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
