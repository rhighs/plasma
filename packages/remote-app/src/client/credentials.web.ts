import type { RemoteAccount } from "@supercode/schema/remote-account"

/**
 * The browser holds no token: the control plane sets httpOnly cookies and the
 * client sends them with `credentials: "include"`, so nothing about the session
 * is reachable from JavaScript. This module exists so the shared provider can
 * treat both platforms the same way, and every function is a deliberate no-op.
 */
/**
 * Which credential this platform uses. Declared as the union in both
 * implementations, not inferred from the value: a literal type makes the
 * other platform's branch provably dead to the type checker, and the code
 * that consumes it has to handle whichever one it was built against.
 */
export type Mode = "bearer" | "cookie"
export const mode: Mode = "cookie"

export async function load(): Promise<RemoteAccount.Tokens | undefined> {
  return undefined
}

export async function save(_tokens: RemoteAccount.Tokens): Promise<void> {
  return undefined
}

export async function clear(): Promise<void> {
  return undefined
}
