export * as Tokens from "./tokens.js"

import { createHmac, randomBytes, timingSafeEqual } from "node:crypto"

/** Access tokens are signed payloads; revocation still works because each request loads its login session row. */
export interface AccessClaims {
  readonly sub: string
  readonly sid: string
  readonly exp: number
}

const separator = "."

function sign(secret: string, payload: string) {
  return createHmac("sha256", secret).update(payload).digest("base64url")
}

export function mintAccess(secret: string, claims: AccessClaims): string {
  const payload = Buffer.from(JSON.stringify(claims)).toString("base64url")
  return `${payload}${separator}${sign(secret, payload)}`
}

export function verifyAccess(secret: string, token: string, now: number): AccessClaims | undefined {
  const index = token.indexOf(separator)
  if (index <= 0) return undefined
  const payload = token.slice(0, index)
  const provided = Buffer.from(token.slice(index + 1))
  const expected = Buffer.from(sign(secret, payload))
  if (provided.length !== expected.length || !timingSafeEqual(provided, expected)) return undefined
  let decoded: unknown
  try {
    decoded = JSON.parse(Buffer.from(payload, "base64url").toString("utf8"))
  } catch {
    return undefined
  }
  if (typeof decoded !== "object" || decoded === null) return undefined
  if (!("sub" in decoded) || !("sid" in decoded) || !("exp" in decoded)) return undefined
  const { sub, sid, exp } = decoded
  if (typeof sub !== "string" || typeof sid !== "string" || typeof exp !== "number") return undefined
  if (exp <= now) return undefined
  return { sub, sid, exp }
}

export function newRefreshToken(): { readonly token: string; readonly hash: string } {
  const token = randomBytes(32).toString("base64url")
  return { token, hash: hashToken(token) }
}

export function hashToken(token: string): string {
  return createHmac("sha256", "refresh").update(token).digest("hex")
}

/** Constant-time comparison for two hex digests. */
export function sameHash(left: string, right: string): boolean {
  const a = Buffer.from(left, "utf8")
  const b = Buffer.from(right, "utf8")
  return a.length === b.length && timingSafeEqual(a, b)
}
