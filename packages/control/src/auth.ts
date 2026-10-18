export * as Auth from "./auth.js"

import { UnauthorizedError } from "@supercode/protocol/errors"
import { RemoteAccount } from "@supercode/schema/remote-account"
import { Effect } from "effect"
import type { Accounts } from "./accounts.js"
import { Tokens } from "./tokens.js"

/**
 * The web app carries the access token in an httpOnly cookie so no token is
 * reachable from JavaScript; the mobile app sends a bearer header from
 * Keychain-backed storage. Both resolve to the same login session row, so
 * revoking a device kills both.
 */
export const accessCookie = "sc_remote_access"
export const refreshCookie = "sc_remote_refresh"

export interface Principal {
  readonly accountID: RemoteAccount.ID
  readonly loginSessionID: RemoteAccount.LoginSessionID
}

export interface RequestHeaders {
  readonly authorization: string | undefined
  readonly cookie: string | undefined
}

export function readCookie(header: string | undefined, name: string): string | undefined {
  if (header === undefined) return undefined
  for (const part of header.split(";")) {
    const index = part.indexOf("=")
    if (index === -1) continue
    if (part.slice(0, index).trim() !== name) continue
    return decodeURIComponent(part.slice(index + 1).trim())
  }
  return undefined
}

export function extractToken(headers: RequestHeaders): string | undefined {
  const authorization = headers.authorization
  if (authorization !== undefined && /^bearer\s+/i.test(authorization))
    return authorization.replace(/^bearer\s+/i, "").trim()
  return readCookie(headers.cookie, accessCookie)
}

export const unauthorized = (message: string) => new UnauthorizedError({ message })

/**
 * Resolves the caller from the request. The signature proves the token is ours
 * and unexpired; the login session row proves the device is still allowed, so
 * revocation takes effect on the next request rather than at token expiry.
 */
export const resolve = (
  accounts: Accounts.Interface,
  secret: string,
  headers: RequestHeaders,
): Effect.Effect<Principal, UnauthorizedError> =>
  Effect.gen(function* () {
    const token = extractToken(headers)
    if (token === undefined) return yield* Effect.fail(unauthorized("Missing access token"))
    const claims = Tokens.verifyAccess(secret, token, Date.now())
    if (claims === undefined) return yield* Effect.fail(unauthorized("Invalid or expired access token"))
    const accountID = RemoteAccount.ID.make(claims.sub)
    const loginSessionID = RemoteAccount.LoginSessionID.make(claims.sid)
    yield* accounts.authorize(accountID, loginSessionID, Date.now())
    return { accountID, loginSessionID }
  })
