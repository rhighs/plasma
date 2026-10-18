export * as Tokens from "./tokens.js"

import { createHmac, randomBytes, timingSafeEqual } from "node:crypto"

/**
 * Access tokens are stateless and short-lived: a signed compact payload, so
 * verifying one costs an HMAC and no database round trip. Revocation is still
 * immediate because every request also loads the login session row it names —
 * the signature proves authenticity, the row proves the device is still
 * allowed.
 *
 * Refresh tokens are opaque random strings. Only their SHA-256 is stored, and
 * the hash is rotated on every use.
 */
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

/**
 * A stable, non-secret fingerprint of a public key, shown to a human during
 * pairing so they can recognize the machine. Not a key id — derived from the
 * key material itself so it survives a re-registration.
 */
export function keyFingerprint(publicKey: string): string {
  const digest = createHmac("sha256", "fingerprint").update(publicKey).digest("hex")
  return digest.slice(0, 32).replace(/(.{4})(?=.)/g, "$1:")
}
